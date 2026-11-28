import { useState } from 'react'
import { faultMessage } from '../../lib/library.ts'
import type { Layout, Settings, Theme } from '../../lib/models.ts'

export function Preferences({ settings, version, onChange }: {
  settings: Settings
  version: string
  onChange: (settings: Partial<Settings>) => Promise<void>
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  async function update(changes: Partial<Settings>) {
    setBusy(true)
    setError('')
    try {
      await onChange(changes)
    } catch (problem) {
      setError(faultMessage(problem))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <header className="page-header"><div><h1>Settings</h1><p>Appearance and batch layout.</p></div></header>
      <section className="settings-section" aria-labelledby="appearance-heading">
        <h2 id="appearance-heading">Appearance</h2>
        <div className="settings-row">
          <div><label htmlFor="theme">Theme</label><p>Follow Windows or choose a theme.</p></div>
          <select id="theme" value={settings.theme} disabled={busy} onChange={(event) => void update({ theme: event.target.value as Theme })}>
            <option value="system">System</option><option value="light">Light</option><option value="dark">Dark</option>
          </select>
        </div>
        <div className="settings-row">
          <div><label htmlFor="layout">Batch view</label><p>Use the same layout across your batches.</p></div>
          <select id="layout" value={settings.layout} disabled={busy} onChange={(event) => void update({ layout: event.target.value as Layout })}>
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
