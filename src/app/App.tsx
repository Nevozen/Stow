import { getVersion } from '@tauri-apps/api/app'
import { Archive, Layers } from 'lucide-react'
import { useEffect, useState } from 'react'

export function App() {
  const [version, setVersion] = useState('')
  const [unavailable, setUnavailable] = useState(false)

  useEffect(() => {
    let current = true
    void getVersion().then(
      (value) => { if (current) setVersion(value) },
      () => { if (current) setUnavailable(true) },
    )
    return () => { current = false }
  }, [])

  return (
    <div className="workspace">
      <aside className="sidebar">
        <div className="wordmark">Stow</div>
        <nav aria-label="Workspace">
          <span className="nav-item" aria-current="page"><Layers size={17} /> Batches</span>
        </nav>
        {version && <small className="sidebar-foot">Version {version}</small>}
      </aside>
      <main className="main-pane">
        <header className="page-header">
          <div>
            <h1>Batches</h1>
            <p>Keep download links together, ready for later.</p>
          </div>
        </header>
        <section className="empty" aria-labelledby="empty-title">
          <div className="empty-icon"><Archive size={22} aria-hidden="true" /></div>
          <h2 id="empty-title">{unavailable ? 'Open Stow on your desktop' : 'No batches yet'}</h2>
          <p>{unavailable ? 'Start Stow with npm run tauri dev.' : 'Your saved batches will appear here.'}</p>
        </section>
      </main>
    </div>
  )
}
