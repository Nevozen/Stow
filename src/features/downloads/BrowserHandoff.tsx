import { Confirm } from '../../components/Confirm.tsx'
import { formatBytes } from '../../lib/format.ts'
import { transfers } from '../../lib/transfers.ts'
import type { BrowserPrompt } from '../../lib/transfers.ts'

export function BrowserFallback({ itemId, label, onClose, onOpen }: {
  itemId: string
  label: string
  onClose: () => void
  onOpen: () => void
}) {
  return <Confirm title="Continue download in browser?" action="Continue in browser" onClose={onClose}
    onConfirm={async () => { await transfers.continueInBrowser(itemId); onOpen() }}>
    <p>Open <strong>{label}</strong> in your browser. If the site asks you to sign in or confirm the download, do it there.</p>
    <p className="small muted">With the Stow companion enabled in Chrome or Edge, Stow will ask to take the download and keep it in this batch.</p>
  </Confirm>
}

export function BrowserOffer({ offer, onClose, onTrack }: {
  offer: BrowserPrompt
  onClose: () => void
  onTrack: () => Promise<void>
}) {
  return <Confirm title={offer.finished ? 'Add browser download to Stow?' : 'Download in Stow?'}
    action={offer.finished ? 'Add to history' : 'Download'} dismiss="Keep in browser"
    onClose={() => { onClose(); void transfers.decideBrowser(offer.id, false).catch(() => {}) }}
    onSuccess={onClose}
    onConfirm={async () => { await transfers.decideBrowser(offer.id, true); await onTrack() }}>
    <p><strong>{offer.filename || offer.label}</strong></p>
    <p className="muted small">{offer.host} &middot; {offer.totalBytes === null ? 'Unknown size' : formatBytes(offer.totalBytes)}</p>
    <p>{offer.finished ? 'Your browser already saved this file.' : "The file will be saved in your browser's download folder."}
      {' '}Stow will track it under <strong>{offer.label}</strong>.</p>
  </Confirm>
}
