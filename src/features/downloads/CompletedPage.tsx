import { Archive, ExternalLink, FolderSearch } from 'lucide-react'
import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, EmptyState, IconButton, SearchBox, SegmentedControl } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { ContextMenu, rowMenuProps } from '../../components/ContextMenu.tsx'
import type { MenuState } from '../../components/ContextMenu.tsx'
import { formatBytes, formatDateTime, isProgramFile } from '../../lib/format.ts'
import { library } from '../../lib/library.ts'
import { transfers } from '../../lib/transfers.ts'
import type { Job } from '../../lib/transfers.ts'
import { useRunner } from './DownloadsPage.tsx'
import { FileTile, RenameFile } from './transferUi.tsx'

type Sort = 'newest' | 'name' | 'size'

type Confirmation =
  | { kind: 'open'; job: Job }
  | { kind: 'remove'; job: Job }
  | { kind: 'delete'; job: Job }

export function CompletedPage({ jobs, error, refresh }: {
  jobs: Job[] | null
  error: string
  refresh: () => Promise<void>
}) {
  const { notice, problem, run, setNotice } = useRunner(refresh)
  const [sort, setSort] = useState<Sort>('newest')
  const [search, setSearch] = useState('')
  const [confirm, setConfirm] = useState<Confirmation>()
  const [renaming, setRenaming] = useState<Job>()
  const shown = (jobs ?? []).filter((job) => job.state === 'completed')
  const term = search.trim().toLowerCase()
  const searched = shown.filter((job) =>
    !term
    || (job.filename ?? '').toLowerCase().includes(term)
    || job.label.toLowerCase().includes(term)
    || job.host.toLowerCase().includes(term))
  searched.sort((a, b) => {
    if (sort === 'name') return (a.filename ?? a.label).localeCompare(b.filename ?? b.label)
    if (sort === 'size') return b.downloadedBytes - a.downloadedBytes
    return (b.finishedAt ?? '').localeCompare(a.finishedAt ?? '')
  })
  const totalBytes = shown.reduce((sum, job) => sum + job.downloadedBytes, 0)
  const missingCount = shown.filter((job) => job.missing).length

  /** Double-click/Enter: open directly, except program-type files which keep the trust confirm. */
  function openRow(job: Job) {
    if (job.missing) {
      setNotice('That file is no longer at its saved location.')
      return
    }
    if (isProgramFile(job.filename ?? job.label)) setConfirm({ kind: 'open', job })
    else void run(() => transfers.openFile(job.id))
  }

  function menu(job: Job): Action[] {
    const itemId = job.itemId
    const items: Action[] = []
    if (!job.missing) {
      items.push(
        { label: 'Open', run: () => setConfirm({ kind: 'open', job }) },
        { label: 'Show in folder', run: () => void run(() => transfers.reveal(job.id)) },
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

  return (
    <>
      <header className="page-header">
        <div><h1>Completed</h1><p>Downloaded files and their transfer history.</p></div>
        {shown.length > 0 && (
          <div className="header-actions">
            <button type="button" className="button" onClick={refresh}>Refresh files</button>
          </div>
        )}
      </header>
      {(error || problem) && <p className="error" role="alert">{problem || error}</p>}
      {notice && <p className="operation-status" role="status">{notice}</p>}
      {shown.length > 0 && (
        <section className="bento stats" aria-label="Completed files">
          <div className="card stat">
            <p className="card-label">Files</p>
            <p className="metric">{shown.length}</p>
          </div>
          <div className="card stat">
            <p className="card-label">Total size</p>
            <p className="metric">{formatBytes(totalBytes)}</p>
          </div>
          {missingCount > 0 && (
            <div className="card stat">
              <p className="card-label">Missing</p>
              <p className="metric danger-text">{missingCount}</p>
            </div>
          )}
        </section>
      )}
      <section className="card" aria-label="Completed files list">
        {shown.length > 0 && (
          <div className="toolbar transfer-toolbar">
            <SegmentedControl label="Sort completed files" value={sort} onChange={setSort}
              options={[
                { value: 'newest', label: 'Newest' },
                { value: 'name', label: 'Name' },
                { value: 'size', label: 'Size' },
              ]} />
            <SearchBox label="Search completed" value={search} onChange={setSearch} />
          </div>
        )}
        {!jobs && !error && <p className="muted" role="status">Loading transfers...</p>}
        {jobs && shown.length === 0 && (
          <EmptyState icon={<Archive size={22} />} title="No completed downloads">
            <p>Completed files will appear here.</p>
          </EmptyState>
        )}
        {jobs && shown.length > 0 && searched.length === 0 && (
          <EmptyState icon={<Archive size={22} />} title="No matching files">
            <p>No completed downloads match this search.</p>
          </EmptyState>
        )}
        {searched.length > 0 && (
          <ul className="transfer-group">
            {searched.map((job) => (
              <CompletedRow key={job.id} job={job} menu={() => menu(job)}
                onOpen={() => openRow(job)}
                onAskOpen={() => setConfirm({ kind: 'open', job })}
                onReveal={() => void run(() => transfers.reveal(job.id))} />
            ))}
          </ul>
        )}
      </section>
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
          <p>Remove <strong>{confirm.job.filename}</strong> from Completed? The file stays on disk and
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
  )
}

function CompletedRow({ job, menu, onOpen, onAskOpen, onReveal }: {
  job: Job
  menu: () => Action[]
  onOpen: () => void
  onAskOpen: () => void
  onReveal: () => void
}) {
  const name = job.filename ?? job.label
  const [contextMenu, setContextMenu] = useState<MenuState>()
  const menuProps = rowMenuProps(setContextMenu, menu, job.label)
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
        <p className={`small numbers ${job.missing ? 'danger-text' : 'muted'}`}>
          {job.missing ? 'File missing' : <>{formatBytes(job.downloadedBytes)}{job.finishedAt ? <> &middot; <time dateTime={job.finishedAt}>{formatDateTime(job.finishedAt)}</time></> : ''}</>}
        </p>
      </div>
      {job.missing && <div className="transfer-badges"><span className="chip state-failed">Missing</span></div>}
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
