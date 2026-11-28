import { useState } from 'react'
import { faultMessage } from '../../lib/library.ts'
import type { Layout, Settings, Theme } from '../../lib/models.ts'

export function Preferences({ settings, version, onChange, onChooseDirectory, onConcurrency }: {
  settings: Settings
  version: string
  onChange: (settings: Partial<Pick<Settings, 'theme' | 'layout'>>) => Promise<void>
  onChooseDirectory: (useDefault: boolean) => Promise<void>
  onConcurrency: (value: number) => Promise<void>
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  async function update(action: () => Promise<void>) {
    setBusy(true)
    setError('')
    try {
      await action()
    } catch (problem) {
      setError(faultMessage(problem))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <header className="page-header"><div><h1>Settings</h1><p>Download and appearance preferences.</p></div></header>
      <section className="settings-section" aria-labelledby="downloads-heading">
        <h2 id="downloads-heading">Downloads</h2>
        <div className="settings-row">
          <div className="download-location"><strong>Download folder</strong><p>{settings.downloadDirectory ?? 'Windows Downloads folder'}</p></div>
          <div className="transfer-actions">
            {settings.downloadDirectory && <button className="button quiet" type="button" disabled={busy}
              onClick={() => void update(() => onChooseDirectory(true))}>Use default</button>}
            <button className="button" type="button" disabled={busy} onClick={() => void update(() => onChooseDirectory(false))}>Choose folder</button>
          </div>
        </div>
        <div className="settings-row">
          <div><label htmlFor="concurrency">Simultaneous direct downloads</label><p>Browser handoffs use the browser&apos;s download settings.</p></div>
          <select id="concurrency" value={settings.concurrency} disabled={busy} onChange={(event) => {
            const value = Number(event.target.value)
            void update(() => onConcurrency(value))
          }}>
            {[1, 2, 3, 4, 5].map((value) => <option key={value} value={value}>{value}</option>)}
          </select>
        </div>
      </section>
      <section className="settings-section" aria-labelledby="browser-heading">
        <h2 id="browser-heading">Browser handoff</h2>
        <p className="muted">To track a download from a site that needs a browser, install the optional Stow companion for Chrome, Edge, or Brave. See the setup steps in the README.</p>
      </section>
      <section className="settings-section" aria-labelledby="appearance-heading">
        <h2 id="appearance-heading">Appearance</h2>
        <div className="settings-row">
          <div><label htmlFor="theme">Theme</label><p>Follow Windows or choose a theme.</p></div>
          <select id="theme" value={settings.theme} disabled={busy} onChange={(event) => {
            const theme = event.target.value as Theme
            void update(() => onChange({ theme }))
          }}>
            <option value="system">System</option><option value="light">Light</option><option value="dark">Dark</option>
          </select>
        </div>
        <div className="settings-row">
          <div><label htmlFor="layout">Batch view</label><p>Use the same layout across your batches.</p></div>
          <select id="layout" value={settings.layout} disabled={busy} onChange={(event) => {
            const layout = event.target.value as Layout
            void update(() => onChange({ layout }))
          }}>
            <option value="list">List</option><option value="grid">Grid</option>
          </select>
        </div>
        {error && <p className="error" role="alert">{error}</p>}
      </section>
      {version && <section className="settings-section">
        <h2>About</h2><p className="muted">Stow {version}</p>
      </section>}
    </>
  )
}
