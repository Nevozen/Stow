import { Check, Copy, ExternalLink, FolderOpen, LoaderCircle } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Modal } from '../../components/controls.tsx'
import { browserNames, EXTENSION_SEEN_KEY, handoff, OFFER_KEY } from '../../lib/handoff.ts'
import type { BrowserKind, SetupStatus } from '../../lib/handoff.ts'
import { faultMessage } from '../../lib/library.ts'

/** First-run recommendation; shown once when a supported browser is installed. */
export function HandoffOffer({ onSetUp, onClose }: { onSetUp: () => void; onClose: () => void }) {
  function answer(next: () => void) {
    localStorage.setItem(OFFER_KEY, 'answered')
    next()
  }
  return (
    <Modal title="Download from sites that need your browser?" onClose={() => answer(onClose)}>
      <div className="dialog-copy">
        <p>Some sites only hand over a file after you sign in or confirm in your browser. Stow can take those downloads over, with full speed and pause.</p>
        <p className="small muted">Setup takes about a minute. You can also do it later in Settings.</p>
      </div>
      <div className="dialog-actions">
        <button type="button" className="button" onClick={() => answer(onClose)}>Not now</button>
        <button type="button" className="button primary" autoFocus onClick={() => answer(onSetUp)}>Set up</button>
      </div>
    </Modal>
  )
}

/** Guided setup: Stow registers itself, then walks the user through loading the extension. */
export function HandoffSetup({ onClose }: { onClose: () => void }) {
  const [status, setStatus] = useState<SetupStatus>()
  const [chosen, setChosen] = useState<BrowserKind>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [copied, setCopied] = useState('')

  useEffect(() => {
    let stopped = false
    let timer: ReturnType<typeof setTimeout> | undefined
    async function poll() {
      try {
        const next = await handoff.status()
        if (!stopped) setStatus(next)
      } catch (problem) {
        if (!stopped) setError(faultMessage(problem))
      }
      if (!stopped) timer = globalThis.setTimeout(poll, 1000)
    }
    void poll()
    return () => {
      stopped = true
      globalThis.clearTimeout(timer)
    }
  }, [])

  const installed = status?.browsers.filter((browser) => browser.installed) ?? []
  const connected = installed.filter((browser) => browser.connected)
  const linked = installed.length > 0 && connected.length === installed.length
  const browser = connected.find(({ kind }) => kind === chosen) ?? connected[0]
  const seen = status?.extensionSeen ?? false

  useEffect(() => {
    if (seen) localStorage.setItem(EXTENSION_SEEN_KEY, '1')
  }, [seen])

  async function run(action: () => Promise<unknown>) {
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

  async function copy(text: string, what: string) {
    await navigator.clipboard.writeText(text)
    setCopied(what)
    globalThis.setTimeout(() => setCopied((current) => current === what ? '' : current), 1500)
  }

  return (
    <Modal title="Set up browser downloads" onClose={onClose} busy={busy}>
      {!status && !error && <p className="muted" role="status">Checking your browsers…</p>}
      {status && installed.length === 0 && (
        <p className="dialog-copy">Stow works with Google Chrome, Microsoft Edge, and Brave. Install one of them, then come back here.</p>
      )}
      {status && installed.length > 0 && (
        <ol className="setup-steps">
          <li className={linked ? 'done' : undefined}>
            <span className="step-mark" aria-hidden="true">{linked ? <Check size={14} /> : 1}</span>
            <div className="step-body">
              <strong>Connect Stow to your browser</strong>
              {linked
                ? <p className="muted small">Connected to {browserNames(connected)}.</p>
                : <>
                    <p className="muted small">Stow registers itself with {browserNames(installed)} for your Windows account. No admin rights needed.</p>
                    <button type="button" className="button primary" disabled={busy}
                      onClick={() => void run(async () => setStatus(await handoff.connect()))}>Connect</button>
                  </>}
            </div>
          </li>
          <li className={seen ? 'done' : linked ? undefined : 'pending'}>
            <span className="step-mark" aria-hidden="true">{seen ? <Check size={14} /> : 2}</span>
            <div className="step-body">
              <strong>Add the Stow extension</strong>
              {seen ? <p className="muted small">The extension is installed.</p> : linked && browser && <>
                {connected.length > 1 && (
                  <label className="setup-browser">Browser
                    <select value={browser.kind} onChange={(event) => setChosen(event.target.value as BrowserKind)}>
                      {connected.map(({ kind, name }) => <option key={kind} value={kind}>{name}</option>)}
                    </select>
                  </label>
                )}
                <ol className="setup-substeps">
                  <li>
                    Open {browser.name}, then go to
                    <span className="setup-copy">
                      <code>{browser.extensionsUrl}</code>
                      <button type="button" className="button quiet" onClick={() => void copy(browser.extensionsUrl, 'url')}>
                        {copied === 'url' ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
                        {copied === 'url' ? 'Copied' : 'Copy'}
                      </button>
                      <button type="button" className="button quiet" disabled={busy}
                        onClick={() => void run(() => handoff.openBrowser(browser.kind))}>
                        <ExternalLink size={14} aria-hidden="true" /> Open {browser.name}
                      </button>
                    </span>
                  </li>
                  <li>Turn on <strong>Developer mode</strong>.</li>
                  <li>
                    Choose <strong>Load unpacked</strong> and select this folder:
                    {status.extensionFolder
                      ? <span className="setup-copy">
                          <code className="setup-path" title={status.extensionFolder}>{status.extensionFolder}</code>
                          <button type="button" className="button quiet" onClick={() => void copy(status.extensionFolder ?? '', 'folder')}>
                            {copied === 'folder' ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
                            {copied === 'folder' ? 'Copied' : 'Copy'}
                          </button>
                          <button type="button" className="button quiet" onClick={() => void run(() => handoff.revealFolder())}>
                            <FolderOpen size={14} aria-hidden="true" /> Show folder
                          </button>
                        </span>
                      : <span className="error small"> This copy of Stow doesn&apos;t include the extension. Reinstall Stow from the latest release.</span>}
                  </li>
                </ol>
                <p className="setup-waiting" role="status"><LoaderCircle size={14} aria-hidden="true" /> Waiting for the extension…</p>
              </>}
            </div>
          </li>
        </ol>
      )}
      {seen && <p className="setup-done" role="status">You&apos;re all set. On a link that needs the browser, choose <strong>Continue in browser</strong> and confirm the download there.</p>}
      {error && <p className="error" role="alert">{error}</p>}
      <div className="dialog-actions">
        <button type="button" className={seen ? 'button primary' : 'button'} onClick={onClose} disabled={busy}>{seen ? 'Done' : 'Close'}</button>
      </div>
    </Modal>
  )
}
