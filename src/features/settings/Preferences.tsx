import { useState } from 'react'
import { HandoffSetup } from '../browser/HandoffSetup.tsx'
import { Confirm } from '../../components/Confirm.tsx'
import { Toggle } from '../../components/controls.tsx'
import { formatSpeed } from '../../lib/format.ts'
import { browserNames, EXTENSION_SEEN_KEY, handoff } from '../../lib/handoff.ts'
import { faultMessage } from '../../lib/library.ts'
import { useLoad } from '../../lib/useLoad.ts'
import type { Layout, Settings, Theme } from '../../lib/models.ts'
import type { UpdateInfo } from '../../lib/updates.ts'
import { CustomLimit, SPEED_PRESETS } from '../downloads/transferUi.tsx'

export function Preferences({ settings, version, onChange, onChooseDirectory, onConcurrency, onSpeedLimit, onConnections, onRememberSessions, onCatchDownloads, onForgetSessions, onStartWithWindows, onAutomaticUpdates, updateInfo, onOpenUpdates, onInstallUpdate }: {
  settings: Settings
  version: string
  onChange: (settings: Partial<Pick<Settings, 'theme' | 'layout'>>) => Promise<void>
  onChooseDirectory: (useDefault: boolean) => Promise<void>
  onConcurrency: (value: number) => Promise<void>
  onSpeedLimit: (value: number | null) => Promise<void>
  onConnections: (value: number) => Promise<void>
  onRememberSessions: (value: boolean) => Promise<void>
  onCatchDownloads: (value: boolean) => Promise<void>
  onForgetSessions: () => Promise<void>
  onStartWithWindows: (value: boolean) => Promise<void>
  onAutomaticUpdates: (value: boolean) => Promise<void>
  updateInfo: UpdateInfo | null
  onOpenUpdates: () => void
  onInstallUpdate: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [customLimit, setCustomLimit] = useState(false)
  const [forgetSessions, setForgetSessions] = useState(false)
  const [setup, setSetup] = useState(false)
  const { data: handoffStatus, reload: reloadHandoff } = useLoad(handoff.status)
  const linked = handoffStatus?.browsers.filter((browser) => browser.connected) ?? []
  const extensionSeen = handoffStatus?.extensionSeen || localStorage.getItem(EXTENSION_SEEN_KEY) === '1'
  const handoffSummary = linked.length === 0
    ? 'Take over downloads that only work in your browser.'
    : extensionSeen
      ? `Connected to ${browserNames(linked)}.`
      : `Connected to ${browserNames(linked)}. Add the extension to finish.`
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

  const limit = settings.speedLimit
  const preset = SPEED_PRESETS.find(({ value }) => value === limit)

  return (
    <div className="settings-page">
      <header className="page-header"><div><h1>Settings</h1><p>App, download, and appearance preferences.</p></div></header>
      {error && <p className="error" role="alert">{error}</p>}
      <section className="settings-section" aria-labelledby="app-heading">
        <h2 id="app-heading">App</h2>
        <div className="group">
          <div className="settings-row">
            <div><label>Start with Windows</label><p>Open Stow in the notification area when you sign in to Windows.</p></div>
            <Toggle label="Start with Windows" checked={settings.startWithWindows} disabled={busy}
              onChange={(on) => void update(() => onStartWithWindows(on))} />
          </div>
          <div className="settings-row">
            <div><label>Check for updates automatically</label><p>Let Stow check GitHub for a new release about once a day.</p></div>
            <Toggle label="Check for updates automatically" checked={settings.checkUpdates} disabled={busy}
              onChange={(on) => void update(() => onAutomaticUpdates(on))} />
          </div>
        </div>
        <p className="group-note">Closing the window keeps Stow running in the notification area. To quit, right-click the Stow icon there and choose Quit.</p>
      </section>
      <section className="settings-section" aria-labelledby="downloads-heading">
        <h2 id="downloads-heading">Downloads</h2>
        <div className="group">
          <div className="settings-row">
            <div className="download-location"><strong>Download folder</strong><p>{settings.downloadDirectory ?? 'Windows Downloads folder'}</p></div>
            <div className="transfer-actions">
              {settings.downloadDirectory && <button className="button quiet" type="button" disabled={busy}
                onClick={() => void update(() => onChooseDirectory(true))}>Use default</button>}
              <button className="button" type="button" disabled={busy} onClick={() => void update(() => onChooseDirectory(false))}>Choose folder</button>
            </div>
          </div>
          <div className="settings-row">
            <div><label htmlFor="concurrency">Simultaneous direct downloads</label></div>
            <select id="concurrency" value={settings.concurrency} disabled={busy} onChange={(event) => {
              const value = Number(event.target.value)
              void update(() => onConcurrency(value))
            }}>
              {[1, 2, 3, 4, 5].map((value) => <option key={value} value={value}>{value}</option>)}
            </select>
          </div>
          <div className="settings-row">
            <div><label htmlFor="connections">Connections per download</label><p>More connections can speed up servers that allow it.</p></div>
            <select id="connections" value={settings.connections} disabled={busy} onChange={(event) => {
              const value = Number(event.target.value)
              void update(() => onConnections(value))
            }}>
              {Array.from({ length: 16 }, (_, index) => index + 1).map((value) => <option key={value} value={value}>{value}</option>)}
            </select>
          </div>
          <div className="settings-row">
            <div><label>Limit download speed</label></div>
            <Toggle label="Limit download speed" checked={limit !== null} disabled={busy}
              onChange={(on) => void update(() => onSpeedLimit(on ? (limit ?? 1024 * 1024) : null))} />
          </div>
          {limit !== null && (
            <div className="settings-row">
              <div><label htmlFor="speed-limit">Maximum speed</label><p>{formatSpeed(limit)}</p></div>
              <div className="settings-control">
                <select id="speed-limit" disabled={busy} value={customLimit || !preset ? 'custom' : String(preset.value)}
                  onChange={(event) => {
                    const value = event.target.value
                    if (value === 'custom') {
                      setCustomLimit(true)
                    } else {
                      setCustomLimit(false)
                      void update(() => onSpeedLimit(Number(value)))
                    }
                  }}>
                  {SPEED_PRESETS.map(({ label, value }) => <option key={value} value={value}>{label}</option>)}
                  <option value="custom">Custom…</option>
                </select>
                {(customLimit || !preset) && (
                  <CustomLimit busy={busy} onApply={(value) => update(() => onSpeedLimit(value))} />
                )}
              </div>
            </div>
          )}
        </div>
        <p className="group-note">Browser handoffs use the browser&apos;s download settings and aren&apos;t limited.</p>
      </section>
      <section className="settings-section" aria-labelledby="browser-heading">
        <h2 id="browser-heading">Browser handoff</h2>
        <div className="group">
          {handoffStatus && (
            <div className="settings-row">
              <div><label>Browser downloads</label><p>{handoffSummary}</p></div>
              <button className="button" type="button" onClick={() => setSetup(true)}>
                {linked.length > 0 && extensionSeen ? 'Set up again' : 'Set up…'}
              </button>
            </div>
          )}
          <div className="settings-row">
            <div><label>Catch browser downloads</label><p>Offer downloads you start in Chrome, Edge, or Brave to Stow.</p></div>
            <Toggle label="Catch browser downloads" checked={settings.catchDownloads} disabled={busy}
              onChange={(on) => void update(() => onCatchDownloads(on))} />
          </div>
          <div className="settings-row">
            <div><label>Remember browser sessions</label><p>Saves the file URL, its cookies, and the browser user agent — encrypted with Windows for your account — so repeats can download without opening the browser.</p></div>
            <Toggle label="Remember browser sessions" checked={settings.rememberSessions} disabled={busy}
              onChange={(on) => void update(() => onRememberSessions(on))} />
          </div>
          <div className="settings-row">
            <div><label>Forget saved sessions</label><p>Deletes every saved browser session. Turning off remembering removes them too.</p></div>
            <button className="button" type="button" disabled={busy} onClick={() => setForgetSessions(true)}>Forget sessions</button>
          </div>
        </div>
      </section>
      <section className="settings-section" aria-labelledby="appearance-heading">
        <h2 id="appearance-heading">Appearance</h2>
        <div className="group">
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
        </div>
      </section>
      {version && <section className="settings-section" aria-labelledby="about-heading">
        <h2 id="about-heading">About</h2>
        <div className="group">
          <div className="settings-row">
            <div><label>Version</label><p>Stow {version}</p></div>
            <button className="button" type="button" onClick={onOpenUpdates}>Check for updates</button>
          </div>
          {updateInfo && (
            <div className="settings-row">
              <div><label>Update</label><p>Stow {updateInfo.version} is available</p></div>
              <button className="button primary" type="button" onClick={onInstallUpdate}>Update now</button>
            </div>
          )}
        </div>
      </section>}
      {setup && <HandoffSetup onClose={() => { setSetup(false); void reloadHandoff() }} />}
      {forgetSessions && (
        <Confirm title="Forget saved sessions?" action="Forget sessions" danger
          onClose={() => setForgetSessions(false)}
          onConfirm={async () => { await onForgetSessions() }}>
          <p>Delete every saved browser session? Links that need one will ask you to use the browser again.</p>
        </Confirm>
      )}
    </div>
  )
}
