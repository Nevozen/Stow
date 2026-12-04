import { ArrowDown, ArrowUp, Pause, Play, RotateCw, X } from 'lucide-react'
import { useState } from 'react'
import { Actions, IconButton } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { ContextMenu, rowMenuProps } from '../../components/ContextMenu.tsx'
import type { MenuState } from '../../components/ContextMenu.tsx'
import { formatBytes, formatEta, formatSpeed } from '../../lib/format.ts'
import { keepsPart, nonterminal, stateLabel } from '../../lib/transfers.ts'
import type { Job, StartingDownload } from '../../lib/transfers.ts'
import { FileTile } from './transferUi.tsx'

export interface RowHandlers {
  menu: (job: Job) => Action[]
  canRetry: (job: Job) => boolean
  onPause: (job: Job) => void
  onResume: (job: Job) => void
  onRetry: (job: Job) => void
  onCancel: (job: Job) => void
}

export function progressText(job: Job): string {
  const downloaded = formatBytes(job.downloadedBytes)
  const amount = job.totalBytes !== null ? `${downloaded} of ${formatBytes(job.totalBytes)}` : downloaded
  if (job.state === 'downloading' && job.retry) {
    const wait = job.retry.inSeconds > 0 ? `reconnecting in ${job.retry.inSeconds}s` : 'reconnecting'
    return `${amount} · Connection lost, ${wait} (attempt ${job.retry.attempt} of ${job.retry.limit})`
  }
  if (job.state === 'downloading') {
    const parts = [amount]
    const speed = job.speedBytes ?? 0
    if (speed > 0) parts.push(formatSpeed(speed))
    if (speed > 0 && job.totalBytes !== null && job.totalBytes > job.downloadedBytes) {
      parts.push(`${formatEta((job.totalBytes - job.downloadedBytes) / speed)} left`)
    }
    return parts.join(' · ')
  }
  if (job.state === 'paused') {
    if (job.source === 'browser' && !job.canResume) return 'Resume in your browser.'
    if (job.source === 'http' && !job.resumable) return 'Paused · Resume restarts from the beginning'
    const bytes = job.totalBytes !== null ? `${downloaded} of ${formatBytes(job.totalBytes)}` : downloaded
    return `Paused · ${bytes}`
  }
  if (job.state === 'queued') return 'Queued'
  if (keepsPart(job)) return `${job.message ?? 'Stopped'} · ${amount} kept, Resume continues from here`
  if (job.state === 'failed' || job.state === 'interrupted') return job.message ?? ''
  if (job.state === 'requires_browser') return job.message ?? 'Continue in your browser to download this file.'
  return ''
}

/** A browser download Stow accepted, shown while Stow opens it. */
export function StartingRow({ download }: { download: StartingDownload }) {
  return (
    <li className="transfer-row" aria-busy="true">
      <FileTile name={download.name} />
      <div className="transfer-description">
        <div className="transfer-title">
          <span className="truncate" title={download.name}>{download.name}</span>
        </div>
        <p className="small muted truncate" title={download.host}>{download.host} &middot; From your browser</p>
        <progress aria-label={`Progress for ${download.name}`} />
        <p className="small numbers muted">
          {download.totalBytes === null ? 'Starting…' : `Starting · ${formatBytes(download.totalBytes)}`}
        </p>
      </div>
      <div className="transfer-badges">
        <span className="chip state-queued" role="status">Starting</span>
      </div>
    </li>
  )
}

export function TransferRow({ job, handlers }: { job: Job; handlers: RowHandlers }) {
  const name = job.filename ?? job.label
  const status = progressText(job)
  const failing = !keepsPart(job) && (job.state === 'failed' || job.state === 'interrupted' || job.state === 'requires_browser')
  const [contextMenu, setContextMenu] = useState<MenuState>()
  return (
    <li className="transfer-row" tabIndex={0} {...rowMenuProps(setContextMenu, () => handlers.menu(job), job.label)}>
      <FileTile name={name} />
      <div className="transfer-description">
        <div className="transfer-title">
          <span className="truncate" title={name}>{name}</span>
        </div>
        <p className="small muted truncate" title={job.filename ? `${job.label} - ${job.host}` : job.host}>
          {job.filename && job.filename !== job.label && <>{job.label} &middot; </>}{job.host}
          {job.source === 'browser' && <> &middot; Browser handoff</>}
          {!job.itemId && <> &middot; Link removed</>}
        </p>
        {(job.state === 'downloading' || job.state === 'paused' || keepsPart(job)) && (
          <progress className={job.state === 'downloading' ? undefined : 'paused'}
            aria-label={`Progress for ${job.label}`}
            value={job.totalBytes === null ? undefined : job.downloadedBytes}
            max={job.totalBytes ?? undefined} />
        )}
        {status && <p className={`small numbers ${failing ? 'danger-text' : 'muted'}`}>{status}</p>}
      </div>
      <div className="transfer-badges">
        {job.priority === 'high' && (
          <span className="priority-chip high"><ArrowUp size={11} aria-hidden="true" /> High</span>
        )}
        {job.priority === 'low' && (
          <span className="priority-chip low"><ArrowDown size={11} aria-hidden="true" /> Low</span>
        )}
        {job.stopping
          ? <span className={`chip ${job.stopping === 'pausing' ? 'state-paused' : 'state-canceled'}`} role="status">
              {job.stopping === 'pausing' ? 'Pausing…' : 'Canceling…'}
            </span>
          : <span className={`chip state-${job.source === 'browser' ? 'browser' : job.state}`}>{stateLabel[job.state]}</span>}
      </div>
      <div className="row-actions">
        {job.canPause && (
          <IconButton className="round" label={`Pause ${job.label}`} onClick={() => handlers.onPause(job)}>
            <Pause size={15} aria-hidden="true" />
          </IconButton>
        )}
        {job.canResume && (
          <IconButton className="round" label={`Resume ${job.label}`} onClick={() => handlers.onResume(job)}>
            <Play size={15} aria-hidden="true" />
          </IconButton>
        )}
        {handlers.canRetry(job) && (
          <IconButton className="round" label={`${keepsPart(job) ? 'Start over' : 'Retry'} ${job.label}`} onClick={() => handlers.onRetry(job)}>
            <RotateCw size={15} aria-hidden="true" />
          </IconButton>
        )}
        {nonterminal(job) && !job.stopping && (
          <IconButton className="round" label={`Cancel ${job.label}`} onClick={() => handlers.onCancel(job)}>
            <X size={15} aria-hidden="true" />
          </IconButton>
        )}
        {handlers.menu(job).length > 0 && <Actions label={`Actions for ${job.label}`} items={handlers.menu(job)} />}
      </div>
      {contextMenu && <ContextMenu {...contextMenu} onClose={() => setContextMenu(undefined)} />}
    </li>
  )
}
