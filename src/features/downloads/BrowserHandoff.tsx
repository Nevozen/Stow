import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Modal } from '../../components/controls.tsx'
import { formatBytes } from '../../lib/format.ts'
import { faultMessage, library } from '../../lib/library.ts'
import type { Batch } from '../../lib/models.ts'
import { transfers } from '../../lib/transfers.ts'
import type { BrowserPrompt, Priority } from '../../lib/transfers.ts'
import { SaveTo } from './transferUi.tsx'

export function BrowserFallback({ itemId, label, onClose, onOpen }: {
  itemId: string
  label: string
  onClose: () => void
  onOpen: () => void
}) {
  return <Confirm title="Continue download in browser?" action="Continue in browser" onClose={onClose}
    onConfirm={async () => { await transfers.continueInBrowser(itemId); onOpen() }}>
    <p>Open <strong>{label}</strong> in your browser. If the site asks you to sign in or confirm the download, do it there.</p>
    <p className="small muted">With the Stow companion enabled in Chrome, Edge, or Brave, Stow will ask to track the download in this batch.</p>
  </Confirm>
}

/** Called once Stow takes the download, with the name chosen at the prompt. */
type Track = (name: string) => Promise<void>

export function BrowserOffer({ offer, onClose, onTrack, onBatch }: {
  offer: BrowserPrompt
  onClose: () => void
  onTrack: Track
  onBatch: (batchId: string) => Promise<void>
}) {
  if (offer.kind === 'catch') {
    return <CatchOffer offer={offer} onClose={onClose} onTrack={onTrack} onBatch={onBatch} />
  }
  return <HandoffOfferPrompt offer={offer} onClose={onClose} onTrack={onTrack} />
}

function HandoffOfferPrompt({ offer, onClose, onTrack }: {
  offer: BrowserPrompt
  onClose: () => void
  onTrack: Track
}) {
  const [filename, setFilename] = useState(offer.filename)
  const [priority, setPriority] = useState<Priority>('normal')
  const [folder, setFolder] = useState<string | null>(null)
  return <Confirm title={offer.finished ? 'Add browser download to Stow?' : 'Download in Stow?'}
    action={offer.finished ? 'Add to history' : 'Download'} dismiss="Keep in browser"
    onClose={() => { onClose(); void transfers.decideBrowser(offer.id, false).catch(() => {}) }}
    onSuccess={onClose}
    onConfirm={async () => {
      await transfers.decideBrowser(offer.id, true, filename.trim() || undefined, priority, undefined, folder)
      await onTrack(filename.trim() || offer.filename || offer.label)
    }}>
    <p><strong>{offer.filename || offer.label}</strong></p>
    <p className="muted small">{offer.host} &middot; {offer.totalBytes === null ? 'Unknown size' : formatBytes(offer.totalBytes)}</p>
    <div className="offer-fields">
      <label>File name
        <input aria-label="File name" value={filename}
          onChange={(event) => setFilename(event.target.value)}
          onFocus={(event) => {
            const dot = event.currentTarget.value.lastIndexOf('.')
            event.currentTarget.setSelectionRange(0, dot > 0 ? dot : event.currentTarget.value.length)
          }} />
      </label>
      <label>Priority
        <select aria-label="Priority" value={priority}
          onChange={(event) => setPriority(event.target.value as Priority)}>
          <option value="high">High</option>
          <option value="normal">Normal</option>
          <option value="low">Low</option>
        </select>
      </label>
    </div>
    {!offer.finished && <SaveTo folder={folder} onChange={setFolder} />}
    <p>{offer.finished
      ? <>Your browser already saved this file. Stow will track it under <strong>{offer.label}</strong>.</>
      : <>Stow downloads it to your download folder under <strong>{offer.label}</strong>. If the site only works in the browser, the browser keeps the download and Stow tracks it.</>}</p>
  </Confirm>
}

function CatchOffer({ offer, onClose, onTrack, onBatch }: {
  offer: BrowserPrompt
  onClose: () => void
  onTrack: Track
  onBatch: (batchId: string) => Promise<void>
}) {
  const [filename, setFilename] = useState(offer.filename)
  const [priority, setPriority] = useState<Priority>('normal')
  const [folder, setFolder] = useState<string | null>(null)
  const [step, setStep] = useState<'offer' | 'batch'>('offer')
  const [batches, setBatches] = useState<Batch[]>([])
  const [target, setTarget] = useState('new')
  const [batchName, setBatchName] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  function decline() {
    onClose()
    void transfers.decideBrowser(offer.id, false).catch(() => {})
  }

  async function perform(action: () => Promise<void>) {
    setBusy(true)
    setError('')
    try {
      await action()
      onClose()
    } catch (problem) {
      setError(faultMessage(problem))
    } finally {
      setBusy(false)
    }
  }

  async function showBatchStep() {
    setBusy(true)
    setError('')
    try {
      const [list, suggested] = await Promise.all([library.batches(), library.nextBatchName()])
      setBatches(list)
      setBatchName(suggested)
      setTarget('new')
      setStep('batch')
    } catch (problem) {
      setError(faultMessage(problem))
    } finally {
      setBusy(false)
    }
  }

  const fields = (showPriority: boolean) => <>
    <p><strong>{offer.filename || offer.label}</strong></p>
    <p className="muted small">{offer.host} &middot; {offer.totalBytes === null ? 'Unknown size' : formatBytes(offer.totalBytes)}</p>
    <div className="offer-fields">
      <label>File name
        <input aria-label="File name" value={filename}
          onChange={(event) => setFilename(event.target.value)}
          onFocus={(event) => {
            const dot = event.currentTarget.value.lastIndexOf('.')
            event.currentTarget.setSelectionRange(0, dot > 0 ? dot : event.currentTarget.value.length)
          }} />
      </label>
      {showPriority && <label>Priority
        <select aria-label="Priority" value={priority}
          onChange={(event) => setPriority(event.target.value as Priority)}>
          <option value="high">High</option>
          <option value="normal">Normal</option>
          <option value="low">Low</option>
        </select>
      </label>}
    </div>
  </>

  if (step === 'batch') {
    return <Modal title="Add to batch" onClose={decline} busy={busy}>
      <div className="dialog-copy">
        {fields(false)}
        <div className="offer-fields">
          <label>Batch
            <select aria-label="Batch" value={target} onChange={(event) => setTarget(event.target.value)}>
              <option value="new">New batch</option>
              {batches.map((batch) => <option key={batch.id} value={batch.id}>{batch.name}</option>)}
            </select>
          </label>
          {target === 'new' && <label>Batch name
            <input aria-label="Batch name" value={batchName}
              onChange={(event) => setBatchName(event.target.value)}
              onFocus={(event) => event.currentTarget.select()} />
          </label>}
        </div>

      </div>
      {error && <p className="error" role="alert">{error}</p>}
      <div className="dialog-actions">
        <button type="button" className="button" disabled={busy} onClick={() => setStep('offer')}>Back</button>
        <button type="button" className="button primary" disabled={busy} onClick={() => void perform(async () => {
          const batch = target === 'new'
            ? { kind: 'new' as const, name: batchName.trim() || null }
            : { kind: 'existing' as const, id: target }
          const batchId = await transfers.decideBrowser(offer.id, true, filename.trim() || undefined, undefined, batch)
          if (batchId) await onBatch(batchId)
        })}>Add to batch</button>
      </div>
    </Modal>
  }

  return <Modal title="Download with Stow?" onClose={decline} busy={busy}>
    <div className="dialog-copy">
      {fields(true)}
      <SaveTo folder={folder} onChange={setFolder} disabled={busy} />
    </div>
    {error && <p className="error" role="alert">{error}</p>}
    <div className="dialog-actions">
      <button type="button" className="button" disabled={busy} onClick={decline} autoFocus>Keep in browser</button>
      <button type="button" className="button" disabled={busy} onClick={() => void showBatchStep()}>Add to batch</button>
      <button type="button" className="button primary" disabled={busy} onClick={() => void perform(async () => {
        await transfers.decideBrowser(offer.id, true, filename.trim() || undefined, priority, undefined, folder)
        await onTrack(filename.trim() || offer.filename || offer.label)
      })}>Download now</button>
    </div>
  </Modal>
}
