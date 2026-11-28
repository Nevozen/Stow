import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { formatBytes } from '../../lib/format.ts'
import { transfers } from '../../lib/transfers.ts'
import type { BrowserPrompt, Priority } from '../../lib/transfers.ts'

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

export function BrowserOffer({ offer, onClose, onTrack }: {
  offer: BrowserPrompt
  onClose: () => void
  onTrack: () => Promise<void>
}) {
  const [filename, setFilename] = useState(offer.filename)
  const [priority, setPriority] = useState<Priority>('normal')
  return <Confirm title={offer.finished ? 'Add browser download to Stow?' : 'Download in Stow?'}
    action={offer.finished ? 'Add to history' : 'Download'} dismiss="Keep in browser"
    onClose={() => { onClose(); void transfers.decideBrowser(offer.id, false).catch(() => {}) }}
    onSuccess={onClose}
    onConfirm={async () => {
      await transfers.decideBrowser(offer.id, true, filename.trim() || undefined, priority)
      await onTrack()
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
    <p>{offer.finished
      ? <>Your browser already saved this file. Stow will track it under <strong>{offer.label}</strong>.</>
      : <>Stow downloads it to your download folder under <strong>{offer.label}</strong>. If the site only works in the browser, the browser keeps the download and Stow tracks it.</>}</p>
  </Confirm>
}
