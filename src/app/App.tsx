import { getVersion } from '@tauri-apps/api/app'
import { listen } from '@tauri-apps/api/event'
import { Archive, Download, Layers, Settings as SettingsIcon } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Confirm } from '../components/Confirm.tsx'
import { BatchView } from '../features/batches/BatchView.tsx'
import { Overview } from '../features/batches/Overview.tsx'
import { BrowserOffer } from '../features/downloads/BrowserHandoff.tsx'
import { TransferPages } from '../features/downloads/TransferPages.tsx'
import { Preferences } from '../features/settings/Preferences.tsx'
import { formatSpeed } from '../lib/format.ts'
import { library } from '../lib/library.ts'
import type { Settings } from '../lib/models.ts'
import { nonterminal, transfers } from '../lib/transfers.ts'
import type { BrowserPrompt } from '../lib/transfers.ts'
import { useLoad } from '../lib/useLoad.ts'

type Page = { type: 'overview' | 'settings' | 'downloads' | 'completed' } | { type: 'batch'; id: string; rename: boolean }

export function App() {
  const [page, setPage] = useState<Page>({ type: 'overview' })
  const version = useLoad(getVersion).data ?? ''
  const { data: settings, error, reload, setData: setSettings } = useLoad(library.settings)
  const { data: jobs, error: transferError, reload: refreshJobs } = useLoad(transfers.jobs)
  const [exitRequested, setExitRequested] = useState(false)
  const [browserOffer, setBrowserOffer] = useState<BrowserPrompt>()
  const active = jobs?.some(nonterminal) ?? false
  const activeCount = jobs?.filter((job) => nonterminal(job) && job.state !== 'requires_browser').length ?? 0
  const downSpeed = jobs?.reduce((sum, job) => sum + (job.state === 'downloading' ? job.speedBytes ?? 0 : 0), 0) ?? 0
  const completions = jobs?.filter((job) => job.state === 'completed').length ?? 0
  const pane = useRef<HTMLElement>(null)

  useEffect(() => {
    document.documentElement.dataset.theme = settings?.theme ?? 'system'
  }, [settings?.theme])

  useEffect(() => {
    if (!active) return
    let stopped = false
    async function tick() {
      await refreshJobs()
      if (!stopped) timer = globalThis.setTimeout(tick, 500)
    }
    let timer = globalThis.setTimeout(tick, 500)
    return () => {
      stopped = true
      globalThis.clearTimeout(timer)
    }
  }, [active, refreshJobs])

  useEffect(() => {
    const close = listen('stow-close-requested', () => setExitRequested(true)).catch(() => undefined)
    return () => { void close.then((unlisten) => unlisten?.()) }
  }, [])

  useEffect(() => {
    const prompt = listen<BrowserPrompt>('stow-browser-prompt', ({ payload }) => setBrowserOffer(payload)).catch(() => undefined)
    const dismissed = listen<string>('stow-browser-dismissed', ({ payload }) => {
      setBrowserOffer((offer) => offer?.id === payload ? undefined : offer)
      void refreshJobs()
    }).catch(() => undefined)
    return () => {
      for (const subscription of [prompt, dismissed]) void subscription.then((unlisten) => unlisten?.())
    }
  }, [refreshJobs])

  function go(to: Page) {
    pane.current?.scrollTo(0, 0)
    if (to.type === 'downloads' || to.type === 'completed') void refreshJobs()
    setPage(to)
  }

  const overview = () => go({ type: 'overview' })
  const savePreferences = async (changes: Partial<Pick<Settings, 'theme' | 'layout'>>) => {
    setSettings(await library.updatePreferences(changes))
  }

  return (
    <div className="workspace">
      <aside className="sidebar">
        <div className="wordmark">Stow</div>
        <nav aria-label="Workspace">
          <button type="button" className="nav-item" aria-label="Batches" aria-current={page.type === 'overview' || page.type === 'batch' ? 'page' : undefined} onClick={overview}>
            <Layers size={17} aria-hidden="true" /> Batches
          </button>
          <button type="button" className="nav-item" aria-label="Downloads" aria-current={page.type === 'downloads' ? 'page' : undefined} onClick={() => go({ type: 'downloads' })}>
            <Download size={17} aria-hidden="true" /> Downloads
            {activeCount > 0 && <span className="nav-count" aria-hidden="true">{activeCount}</span>}
          </button>
          <button type="button" className="nav-item" aria-label="Completed" aria-current={page.type === 'completed' ? 'page' : undefined} onClick={() => go({ type: 'completed' })}>
            <Archive size={17} aria-hidden="true" /> Completed
          </button>
        </nav>
        <nav className="bottom-nav" aria-label="Preferences">
          <button type="button" className="nav-item" aria-label="Settings" aria-current={page.type === 'settings' ? 'page' : undefined} onClick={() => go({ type: 'settings' })}>
            <SettingsIcon size={17} aria-hidden="true" /> Settings
          </button>
        </nav>
        {downSpeed > 0 && <p className="sidebar-speed">↓ {formatSpeed(downSpeed)}</p>}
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
            onSpeedLimit={async (value) => setSettings(await transfers.updateSpeedLimit(value))} />
        ) : page.type === 'downloads' || page.type === 'completed' ? (
          <TransferPages key={page.type} completedPage={page.type === 'completed'} jobs={jobs} error={transferError}
            refresh={refreshJobs} settings={settings}
            onSpeedLimit={async (value) => setSettings(await transfers.updateSpeedLimit(value))} />
        ) : (
          <Overview completions={completions} open={(id, rename = false) => go({ type: 'batch', id, rename })} />
        )}
      </main>
      {browserOffer && !exitRequested && <BrowserOffer key={browserOffer.id} offer={browserOffer}
        onClose={() => setBrowserOffer(undefined)}
        onTrack={async () => { go({ type: 'downloads' }); await refreshJobs() }} />}
      {exitRequested && <Confirm title="Stop downloads and exit?" action="Stop and exit" dismiss="Keep Stow open" danger
        onClose={() => setExitRequested(false)} onConfirm={transfers.stopAndExit}>
        <p>Queued, downloading, and paused transfers will stop. Your links and history stay saved. Retry interrupted downloads when you reopen Stow.</p>
      </Confirm>}
    </div>
  )
}
