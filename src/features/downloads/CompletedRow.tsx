import { ExternalLink, FolderSearch } from 'lucide-react'
import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, IconButton } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { ContextMenu, rowMenuProps } from '../../components/ContextMenu.tsx'
import type { MenuState } from '../../components/ContextMenu.tsx'
import { formatBytes, formatDateTime, isProgramFile } from '../../lib/format.ts'
import { library } from '../../lib/library.ts'
import { transfers } from '../../lib/transfers.ts'
import type { Job } from '../../lib/transfers.ts'
import { FileTile, RenameFile } from './transferUi.tsx'

type Confirmation =
  | { kind: 'open'; job: Job }
  | { kind: 'remove'; job: Job }
  | { kind: 'delete'; job: Job }

const JUST_FINISHED_MS = 4000

type Run = (action: () => Promise<unknown>, message?: string) => Promise<void>

export function useCompletedRows({ run, refresh, setNotice }: {
  run: Run
  refresh: () => Promise<void>
  setNotice: (notice: string) => void
}) {
  const [confirm, setConfirm] = useState<Confirmation>()
  const [renaming, setRenaming] = useState<Job>()

  function askOpen(job: Job) {
    setConfirm({ kind: 'open', job })
  }

  function reveal(job: Job) {
    void run(() => transfers.reveal(job.id))
  }

  /** Double-click/Enter: open directly, except program-type files which keep the trust confirm. */
  function openRow(job: Job) {
    if (job.missing) {
      setNotice('That file is no longer at its saved location.')
      return
    }
    if (isProgramFile(job.filename ?? job.label)) askOpen(job)
    else void run(() => transfers.openFile(job.id))
  }

  function menu(job: Job): Action[] {
    const itemId = job.itemId
    const items: Action[] = []
    if (!job.missing) {
      items.push(
        { label: 'Open', run: () => askOpen(job) },
        { label: 'Show in folder', run: () => reveal(job) },
        { label: 'Rename…', run: () => setRenaming(job) },
        { label: 'Move to…', run: () => void run(async () => {
          if (await transfers.moveFile(job.id)) setNotice('File moved.')
        }) },
      )
    }
    if (itemId) {
      items.push(
        { label: 'Download again', run: () => void run(() => transfers.start(itemId, 'redownload')) },
        { label: 'Copy link', run: () => void run(async () => navigator.clipboard.writeText(await library.originalUrl(itemId)), 'Link copied.') },
        { label: 'Open in browser', run: () => void run(() => library.openLink(itemId)) },
      )
    }
    items.push({ label: 'Remove from list…', danger: true, run: () => setConfirm({ kind: 'remove', job }) })
    if (!job.missing) {
      items.push({ label: 'Delete file…', danger: true, run: () => setConfirm({ kind: 'delete', job }) })
    }
    return items
  }

  const dialogs = <>
    {confirm?.kind === 'open' && (
      <Confirm title="Open downloaded file?" action="Open file"
        onClose={() => setConfirm(undefined)}
        onConfirm={async () => { await transfers.openFile(confirm.job.id); await refresh() }}>
        <p>Open <strong>{confirm.job.filename}</strong> with the system default? Only open files you trust.</p>
      </Confirm>
    )}
    {confirm?.kind === 'remove' && (
      <Confirm title="Remove from the list?" action="Remove from list" danger
        onClose={() => setConfirm(undefined)}
        onConfirm={async () => { await transfers.remove([confirm.job.id]); await refresh() }}>
        <p>Remove <strong>{confirm.job.filename}</strong> from the list? The file stays on disk and
          its saved link becomes downloadable again.</p>
      </Confirm>
    )}
    {confirm?.kind === 'delete' && (
      <Confirm title="Delete downloaded file?" action="Delete file" danger
        onClose={() => setConfirm(undefined)}
        onConfirm={async () => { await transfers.remove([confirm.job.id], true); await refresh() }}>
        <p>Move <strong>{confirm.job.filename}</strong> to the Recycle Bin and remove it from the list?</p>
      </Confirm>
    )}
    {renaming && (
      <RenameFile job={renaming} onClose={() => setRenaming(undefined)}
        onSaved={() => { setRenaming(undefined); void refresh() }} />
    )}
  </>

  return { menu, openRow, askOpen, reveal, dialogs }
}

export function CompletedRow({ job, menu, onOpen, onAskOpen, onReveal }: {
  job: Job
  menu: () => Action[]
  onOpen: () => void
  onAskOpen: () => void
  onReveal: () => void
}) {
  const name = job.filename ?? job.label
  const [contextMenu, setContextMenu] = useState<MenuState>()
  const menuProps = rowMenuProps(setContextMenu, menu, job.label)
  // A row that appears as its download finishes shows a full bar for a
  // moment, so a download that only took a moment is still seen finishing.
  const [shownAt] = useState(Date.now)
  const justFinished = job.finishedAt !== null && shownAt - Date.parse(job.finishedAt) < JUST_FINISHED_MS
  return (
    <li className="transfer-row" tabIndex={0}
      onContextMenu={menuProps.onContextMenu}
      onKeyDown={(event) => {
        if (event.key === 'Enter') onOpen()
        else menuProps.onKeyDown(event)
      }}
      onDoubleClick={onOpen}>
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
        {justFinished && !job.missing && <progress className="finished" aria-label={`${name} finished`} value={1} max={1} />}
        <p className={`small numbers ${job.missing ? 'danger-text' : 'muted'}`}>
          {job.missing ? 'File missing' : <>{formatBytes(job.downloadedBytes)}{job.finishedAt ? <> &middot; <time dateTime={job.finishedAt}>{formatDateTime(job.finishedAt)}</time></> : ''}</>}
        </p>
      </div>
      <div className="transfer-badges">
        <span className="chip state-completed">Completed</span>
        {job.missing && <span className="chip state-failed">Missing</span>}
      </div>
      <div className="row-actions">
        {!job.missing && (
          <>
            <IconButton className="round" label={`Open ${name}`} onClick={onAskOpen}>
              <ExternalLink size={15} aria-hidden="true" />
            </IconButton>
            <IconButton className="round" label={`Show ${name} in folder`} onClick={onReveal}>
              <FolderSearch size={15} aria-hidden="true" />
            </IconButton>
          </>
        )}
        <Actions label={`Actions for ${job.label}`} items={menu()} />
      </div>
      {contextMenu && <ContextMenu {...contextMenu} onClose={() => setContextMenu(undefined)} />}
    </li>
  )
}
