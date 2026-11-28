import { getVersion } from '@tauri-apps/api/app'
import { Layers, Settings as SettingsIcon } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { BatchView } from '../features/batches/BatchView.tsx'
import { Overview } from '../features/batches/Overview.tsx'
import { Preferences } from '../features/settings/Preferences.tsx'
import { library } from '../lib/library.ts'
import type { Settings } from '../lib/models.ts'
import { useLoad } from '../lib/useLoad.ts'

type Page = { type: 'overview' | 'settings' } | { type: 'batch'; id: string; rename: boolean }

export function App() {
  const [page, setPage] = useState<Page>({ type: 'overview' })
  const version = useLoad(getVersion).data ?? ''
  const { data: settings, error, reload, setData: setSettings } = useLoad(library.settings)
  const pane = useRef<HTMLElement>(null)

  useEffect(() => {
    document.documentElement.dataset.theme = settings?.theme ?? 'system'
  }, [settings?.theme])

  function go(to: Page) {
    pane.current?.scrollTo(0, 0)
    setPage(to)
  }

  const overview = () => go({ type: 'overview' })
  const savePreferences = async (changes: Partial<Settings>) => {
    setSettings(await library.updatePreferences(changes))
  }

  return (
    <div className="workspace">
      <aside className="sidebar">
        <div className="wordmark">Stow</div>
        <nav aria-label="Workspace">
          <button type="button" className="nav-item" aria-current={page.type !== 'settings' ? 'page' : undefined} onClick={overview}>
            <Layers size={17} aria-hidden="true" /> Batches
          </button>
        </nav>
        <nav className="bottom-nav" aria-label="Preferences">
          <button type="button" className="nav-item" aria-current={page.type === 'settings' ? 'page' : undefined} onClick={() => go({ type: 'settings' })}>
            <SettingsIcon size={17} aria-hidden="true" /> Settings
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
            onLayout={(layout) => savePreferences({ layout })} onBack={overview} />
        ) : page.type === 'settings' ? (
          <Preferences settings={settings} version={version} onChange={savePreferences} />
        ) : (
          <Overview open={(id, rename = false) => go({ type: 'batch', id, rename })} />
        )}
      </main>
    </div>
  )
}
