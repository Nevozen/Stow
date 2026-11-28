import { Archive, ExternalLink, FolderSearch } from 'lucide-react'
import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, EmptyState, IconButton, SearchBox, SegmentedControl } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { formatBytes, formatDateTime } from '../../lib/format.ts'
import { library } from '../../lib/library.ts'
import { transfers } from '../../lib/transfers.ts'
import type { Job } from '../../lib/transfers.ts'
import { useRunner } from './DownloadsPage.tsx'
import { FileTile } from './transferUi.tsx'

type Sort = 'newest' | 'name' | 'size'

export function CompletedPage({ jobs, error, refresh }: {
  jobs: Job[] | null
  error: string
  refresh: () => Promise<void>
}) {
  const { notice, problem, run } = useRunner(refresh)
  const [sort, setSort] = useState<Sort>('newest')
  const [search, setSearch] = useState('')
  const [opening, setOpening] = useState<Job>()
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

  function menu(job: Job): Action[] {
    const itemId = job.itemId
    if (!itemId) return []
    return [
      { label: 'Copy link', run: () => void run(async () => navigator.clipboard.writeText(await library.originalUrl(itemId)), 'Link copied.') },
      { label: 'Open in browser', run: () => void run(() => library.openLink(itemId)) },
    ]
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
            {searched.map((job) => {
              const name = job.filename ?? job.label
              return (
                <li className="transfer-row" key={job.id}>
                  <FileTile name={name} />
                  <div className="transfer-description">
                    <div className="transfer-title">
                      <span className="truncate" title={name}>{name}</span>
                      {job.missing && <span className="chip state-failed">Missing</span>}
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
                  <div className="row-actions">
                    {!job.missing && (
                      <>
                        <IconButton className="round" label={`Open ${name}`} onClick={() => setOpening(job)}>
                          <ExternalLink size={15} aria-hidden="true" />
                        </IconButton>
                        <IconButton className="round" label={`Show ${name} in folder`}
                          onClick={() => void run(() => transfers.reveal(job.id))}>
                          <FolderSearch size={15} aria-hidden="true" />
                        </IconButton>
                      </>
                    )}
                    {menu(job).length > 0 && <Actions label={`Actions for ${job.label}`} items={menu(job)} />}
                  </div>
                </li>
              )
            })}
          </ul>
        )}
      </section>
      {opening && (
        <Confirm title="Open downloaded file?" action="Open file"
          onClose={() => setOpening(undefined)}
          onConfirm={async () => { await transfers.openFile(opening.id); await refresh() }}>
          <p>Open <strong>{opening.filename}</strong> with the system default? Only open files you trust.</p>
        </Confirm>
      )}
    </>
  )
}
