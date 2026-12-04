import { getVersion } from '@tauri-apps/api/app'
import { listen } from '@tauri-apps/api/event'
import { Download, Layers, Settings as SettingsIcon } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Confirm } from '../components/Confirm.tsx'
import { BatchView } from '../features/batches/BatchView.tsx'
import { HandoffOffer, HandoffSetup } from '../features/browser/HandoffSetup.tsx'
import { Overview } from '../features/batches/Overview.tsx'
import { BrowserOffer } from '../features/downloads/BrowserHandoff.tsx'
import { DownloadsPage } from '../features/downloads/DownloadsPage.tsx'
import { Preferences } from '../features/settings/Preferences.tsx'
import { UpdateDialog } from '../features/updates/UpdateDialog.tsx'
import { handoff, OFFER_KEY } from '../lib/handoff.ts'
import { library } from '../lib/library.ts'
import { lifecycle } from '../lib/lifecycle.ts'
import { nonterminal, transfers } from '../lib/transfers.ts'
import type { BrowserPrompt, StartingDownload } from '../lib/transfers.ts'
import { updates } from '../lib/updates.ts'
import type { UpdateInfo } from '../lib/updates.ts'
import { useLoad } from '../lib/useLoad.ts'

type Page = { type: 'overview' | 'settings' | 'downloads' } | { type: 'batch'; id: string; rename: boolean }

export function App() {
  const [page, setPage] = useState<Page>({ type: 'overview' })
  const version = useLoad(getVersion).data ?? ''
  const { data: settings, error, reload, setData: setSettings } = useLoad(library.settings)
  const { data: jobs, error: transferError, reload: refreshJobs } = useLoad(transfers.jobs)
  const [exitRequested, setExitRequested] = useState(false)
  const [availableUpdate, setAvailableUpdate] = useState<UpdateInfo | null>(null)
  const [updateDialog, setUpdateDialog] = useState<{ initial: UpdateInfo | null; check: boolean } | null>(null)
  const [browserOffers, setBrowserOffers] = useState<BrowserPrompt[]>([])
  const [accepted, setAccepted] = useState<StartingDownload[]>([])
  const [handoffStep, setHandoffStep] = useState<'offer' | 'setup'>()
  // Accepted browser downloads show until their job does.
  const starting = accepted.filter(({ id }) => !jobs?.some((job) => job.id === id))
  const active = (jobs?.some(nonterminal) ?? false) || starting.length > 0
  const activeCount = (jobs?.filter((job) => nonterminal(job) && job.state !== 'requires_browser').length ?? 0) + starting.length
  const completions = jobs?.filter((job) => job.state === 'completed').length ?? 0
  const pane = useRef<HTMLElement>(null)

  useEffect(() => {
    document.documentElement.dataset.theme = settings?.theme ?? 'system'
  }, [settings?.theme])

  // Recommend browser downloads once, when a supported browser is installed
  // and Stow isn't connected to any yet.
  const libraryOpen = settings !== null
  useEffect(() => {
    if (!libraryOpen || localStorage.getItem(OFFER_KEY)) return
    let cancelled = false
    handoff.status().then((status) => {
      if (!cancelled && status.browsers.some((browser) => browser.installed)
        && !status.browsers.some((browser) => browser.connected)) setHandoffStep('offer')
    }).catch(() => undefined)
    return () => { cancelled = true }
  }, [libraryOpen])

  // Fast polling while transfers run; a slow idle poll still picks up jobs
  // that start outside the UI, such as a browser handoff. A hidden window
  // polls less and skips idle polls entirely.
  useEffect(() => {
    let stopped = false
    const interval = () => active ? (document.hidden ? 2000 : 500) : 3000
    async function tick() {
      if (active || !document.hidden) await refreshJobs()
      if (!stopped) timer = globalThis.setTimeout(tick, interval())
    }
    let timer = globalThis.setTimeout(tick, interval())
    return () => {
      stopped = true
      globalThis.clearTimeout(timer)
    }
  }, [active, refreshJobs])

  // Stow says when a download starts or finishes, so one that only takes a
  // moment still shows while it runs instead of at the next poll.
  useEffect(() => {
    const changed = listen('stow-jobs-changed', () => {
      if (!document.hidden) void refreshJobs()
    }).catch(() => undefined)
    return () => { void changed.then((unlisten) => unlisten?.()) }
  }, [refreshJobs])

  // Stow creates this window only when it's opened, so requests from the tray
  // or a quit can arrive before the page listens. Take them once listening.
  useEffect(() => {
    const take = () => lifecycle.takeIntents().then((intents) => {
      if (intents.closeRequested) setExitRequested(true)
      if (intents.checkUpdates) setUpdateDialog({ initial: null, check: true })
    }).catch(() => undefined)
    const intent = listen('stow-ui-intent', () => void take()).then((unlisten) => { void take(); return unlisten }).catch(() => undefined)
    const updateAvailable = listen<UpdateInfo>('stow-update-available', ({ payload }) => setAvailableUpdate(payload)).then((unlisten) => {
      void updates.pending().then((update) => { if (update) setAvailableUpdate(update) }).catch(() => undefined)
      return unlisten
    }).catch(() => undefined)
    return () => {
      for (const subscription of [intent, updateAvailable]) void subscription.then((unlisten) => unlisten?.())
    }
  }, [])

  // Stow owns its context menus; suppress the WebView's native one except in text fields.
  useEffect(() => {
    const suppress = (event: MouseEvent) => {
      const target = event.target as HTMLElement
      if (target.closest('input, textarea, [contenteditable="true"]')) return
      event.preventDefault()
    }
    document.addEventListener('contextmenu', suppress)
    return () => document.removeEventListener('contextmenu', suppress)
  }, [])

  useEffect(() => {
    const add = (payload: BrowserPrompt) => {
      setBrowserOffers((offers) => offers.some((offer) => offer.id === payload.id) ? offers : [...offers, payload])
    }
    const prompt = listen<BrowserPrompt>('stow-browser-prompt', ({ payload }) => add(payload)).then((unlisten) => {
      // Prompts that opened this window arrived before it listened.
      void transfers.browserPrompts().then((prompts) => prompts.forEach(add)).catch(() => undefined)
      return unlisten
    }).catch(() => undefined)
    const dismissed = listen<string>('stow-browser-dismissed', ({ payload }) => {
      setBrowserOffers((offers) => offers.filter((offer) => offer.id !== payload))
      setAccepted((downloads) => downloads.filter((download) => download.id !== payload))
      void refreshJobs()
    }).catch(() => undefined)
    return () => {
      for (const subscription of [prompt, dismissed]) void subscription.then((unlisten) => unlisten?.())
    }
  }, [refreshJobs])

  function go(to: Page) {
    pane.current?.scrollTo(0, 0)
    if (to.type === 'downloads') void refreshJobs()
    setPage(to)
  }

  const overview = () => go({ type: 'overview' })
  const savePreferences = async (changes: Parameters<typeof library.updatePreferences>[0]) => {
    setSettings(await library.updatePreferences(changes))
  }

  return (
    <div className="workspace">
      <aside className="rail">
        <div className="rail-logo" aria-hidden="true">S</div>
        <nav aria-label="Workspace">
          <button type="button" className="nav-item" aria-label="Batches" title="Batches" aria-current={page.type === 'overview' || page.type === 'batch' ? 'page' : undefined} onClick={overview}>
            <Layers size={19} aria-hidden="true" />
          </button>
          <button type="button" className="nav-item" aria-label="Downloads" title="Downloads" aria-current={page.type === 'downloads' ? 'page' : undefined} onClick={() => go({ type: 'downloads' })}>
            <Download size={19} aria-hidden="true" />
            {activeCount > 0 && <span className="nav-count" aria-hidden="true">{activeCount}</span>}
          </button>
        </nav>
        <nav className="bottom-nav" aria-label="Preferences">
          <button type="button" className="nav-item" aria-label="Settings" title="Settings" aria-current={page.type === 'settings' ? 'page' : undefined} onClick={() => go({ type: 'settings' })}>
            <SettingsIcon size={19} aria-hidden="true" />
            {availableUpdate && <span className="nav-update" title="Update available" aria-hidden="true" />}
          </button>
        </nav>
      </aside>
      <main className="main-pane" ref={pane}>
        {!settings ? <>
          <header className="page-header"><h1>{page.type === 'settings' ? 'Settings' : 'Batches'}</h1></header>
          {error ? <div className="inline-alert">
            <p className="error" role="alert">{error}</p>
            <button type="button" className="button" onClick={reload}>Try again</button>
          </div> : <p className="muted" role="status">Opening library...</p>}
        </> : page.type === 'batch' ? (
          <BatchView key={page.id} id={page.id} renameInitially={page.rename} layout={settings.layout}
            onLayout={(layout) => savePreferences({ layout })} onBack={overview}
            jobs={jobs ?? []} refreshJobs={refreshJobs} transferError={transferError} />
        ) : page.type === 'settings' ? (
          <Preferences settings={settings} version={version} onChange={savePreferences}
            onChooseDirectory={async (useDefault) => setSettings(await library.chooseDirectory(useDefault))}
            onConcurrency={async (value) => { setSettings(await library.updateConcurrency(value)); await refreshJobs() }}
            onSpeedLimit={async (value) => setSettings(await transfers.updateSpeedLimit(value))}
            onConnections={async (value) => setSettings(await transfers.updateConnections(value))}
            onRememberSessions={async (value) => setSettings(await library.updateRememberSessions(value))}
            onCatchDownloads={async (value) => setSettings(await library.updateCatchDownloads(value))}
            onForgetSessions={async () => { await library.forgetSessions() }}
            onStartWithWindows={async (value) => setSettings(await library.updateStartWithWindows(value))}
            onAutomaticUpdates={async (value) => setSettings(await library.updateCheckUpdates(value))}
            updateInfo={availableUpdate}
            onOpenUpdates={() => setUpdateDialog({ initial: null, check: true })}
            onInstallUpdate={() => availableUpdate && setUpdateDialog({ initial: availableUpdate, check: false })} />
        ) : page.type === 'downloads' ? (
          <DownloadsPage jobs={jobs} starting={starting} error={transferError} refresh={refreshJobs} settings={settings}
            onSpeedLimit={async (value) => setSettings(await transfers.updateSpeedLimit(value))} />
        ) : (
          <Overview completions={completions} open={(id, rename = false) => go({ type: 'batch', id, rename })}
            layout={settings.overviewLayout}
            onLayout={(overviewLayout) => savePreferences({ overviewLayout })} />
        )}
      </main>
      {handoffStep === 'offer' && browserOffers.length === 0 && !exitRequested && (
        <HandoffOffer onSetUp={() => setHandoffStep('setup')} onClose={() => setHandoffStep(undefined)} />
      )}
      {handoffStep === 'setup' && !exitRequested && <HandoffSetup onClose={() => setHandoffStep(undefined)} />}
      {browserOffers[0] && !exitRequested && <BrowserOffer key={browserOffers[0].id} offer={browserOffers[0]}
        onClose={() => setBrowserOffers((offers) => offers.filter((offer) => offer.id !== browserOffers[0]?.id))}
        onTrack={async (name) => {
          const { id, host, totalBytes } = browserOffers[0]
          setAccepted((downloads) => [...downloads.filter((download) => download.id !== id), { id, name, host, totalBytes }])
          // Stow says when the browser hands it over; this only covers a lost message.
          globalThis.setTimeout(() => setAccepted((downloads) => downloads.filter((download) => download.id !== id)), 120_000)
          go({ type: 'downloads' })
          await refreshJobs()
        }}
        onBatch={async (id) => { go({ type: 'batch', id, rename: false }); await refreshJobs() }} />}
      {updateDialog && !exitRequested && <UpdateDialog currentVersion={version}
        initialUpdate={updateDialog.initial} checkOnOpen={updateDialog.check} activeDownloads={active} onUpdate={setAvailableUpdate}
        onClose={() => setUpdateDialog(null)} />}
      {exitRequested && <Confirm title="Stop downloads and quit?" action="Stop and quit" dismiss="Keep Stow open" danger
        onClose={() => setExitRequested(false)} onConfirm={transfers.stopAndExit}>
        <p>Queued, downloading, and paused transfers will stop. Your links and history stay saved. Retry interrupted downloads when you reopen Stow.</p>
      </Confirm>}
    </div>
  )
}
