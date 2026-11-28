import { useState } from 'react'
import { Modal } from '../../components/controls.tsx'
import { faultCode, faultMessage, library } from '../../lib/library.ts'
import type { Item } from '../../lib/models.ts'

export function AddLink({ batchId, onClose, onBulk, onSaved }: {
  batchId: string
  onClose: () => void
  onBulk: () => void
  onSaved: (item: Item, download: boolean) => Promise<void>
}) {
  const [url, setUrl] = useState('')
  const [label, setLabel] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [duplicate, setDuplicate] = useState(false)
  const [downloadDuplicate, setDownloadDuplicate] = useState(false)

  async function add(allowDuplicate: boolean, download = false) {
    setBusy(true)
    setError('')
    try {
      const item = await library.addLink(batchId, url, label, allowDuplicate)
      await onSaved(item, download)
      onClose()
    } catch (problem) {
      setDuplicate(faultCode(problem) === 'duplicate')
      setDownloadDuplicate(download)
      setError(faultMessage(problem))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal title="Add link" onClose={onClose} busy={busy}>
      <form className="dialog-form" onSubmit={(event) => { event.preventDefault(); void add(false) }}>
        <label>URL
          <input type="text" inputMode="url" value={url} onChange={(event) => {
            setUrl(event.target.value)
            setError('')
            setDuplicate(false)
          }} placeholder="https://example.com/file.zip" spellCheck={false} autoComplete="off" autoFocus required />
        </label>
        <label>Label <span className="muted">(optional)</span>
          <input value={label} placeholder="Use the file name or host" onChange={(event) => setLabel(event.target.value)} />
        </label>
        <p className="muted small">Saving a link does not contact the host or start a download.</p>
        <div><button type="button" className="button quiet" onClick={onBulk} disabled={busy}>Paste multiple links</button></div>
        {error && <p className={duplicate ? 'warning-text' : 'error'} role="alert">{error}</p>}
        <div className="dialog-actions">
          <button type="button" className="button" onClick={onClose} disabled={busy}>Cancel</button>
          {duplicate
            ? <button type="button" className="button" disabled={busy} onClick={() => void add(true, downloadDuplicate)}>
              {downloadDuplicate ? 'Add duplicate and download' : 'Add duplicate'}
            </button>
            : <button type="button" className="button" disabled={busy || !url.trim()} onClick={() => void add(false, true)}>Download now</button>}
          <button type="submit" className="button primary" disabled={busy}>Add to batch</button>
        </div>
      </form>
    </Modal>
  )
}

export function RenameLink({ item, onClose, onSaved }: { item: Item; onClose: () => void; onSaved: () => Promise<void> }) {
  const [label, setLabel] = useState(item.displayLabel)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  return (
    <Modal title="Edit label" onClose={onClose} busy={busy}>
      <form className="dialog-form" onSubmit={async (event) => {
        event.preventDefault()
        setBusy(true)
        try {
          await library.renameLink(item.id, label)
          await onSaved()
          onClose()
        } catch (problem) {
          setError(faultMessage(problem))
        } finally {
          setBusy(false)
        }
      }}>
        <label>Label
          <input value={label} onChange={(event) => setLabel(event.target.value)} autoFocus onFocus={(event) => event.target.select()} required />
        </label>
        <p className="muted small">This does not change the link or the filename on disk.</p>
        {error && <p className="error" role="alert">{error}</p>}
        <div className="dialog-actions">
          <button type="button" className="button" onClick={onClose} disabled={busy}>Cancel</button>
          <button type="submit" className="button primary" disabled={busy}>Save label</button>
        </div>
      </form>
    </Modal>
  )
}
