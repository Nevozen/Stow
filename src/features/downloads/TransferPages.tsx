import { Archive, Download, ExternalLink, FolderOpen } from 'lucide-react'
import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, EmptyState } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { formatBytes, formatDateTime } from '../../lib/format.ts'
import { faultMessage, library } from '../../lib/library.ts'
import { itemJobs, nonterminal, stateLabel, transfers } from '../../lib/transfers.ts'
import type { Job } from '../../lib/transfers.ts'
import { BrowserFallback } from './BrowserHandoff.tsx'

type Confirmation = { action: 'cancel' | 'open'; job: Job }

export function TransferPages({ completedPage, jobs, error, refresh }: {
  completedPage: boolean
  jobs: Job[] | null
  error: string
  refresh: () => Promise<void>
}) {
  const [confirm, setConfirm] = useState<Confirmation>()
  const [notice, setNotice] = useState('')
  const [problem, setProblem] = useState('')
  const [browser, setBrowser] = useState<Job>()
  const { latest, completed } = itemJobs(jobs ?? [])
  const shown = jobs?.filter((job) => (job.state === 'completed') === completedPage) ?? []
  const active = shown.filter(nonterminal)
  const previous = shown.filter((job) => !nonterminal(job))

  async function run(action: () => Promise<unknown>, message = '') {
    setProblem('')
    setNotice('')
    try {
      await action()
      await refresh()
      if (message) setNotice(message)
    } catch (error) {
      setProblem(faultMessage(error))
    }
  }

  function actions(job: Job): Action[] {
    const itemId = job.itemId
    if (nonterminal(job)) return [
      ...(job.canPause ? [{ label: 'Pause', run: () => void run(() => transfers.pause(job.id)) }] : []),
      ...(job.state === 'paused' && job.source === 'http' ? [{ label: 'Resume', run: () => void run(() => transfers.resume(job.id)) }] : []),
      { label: 'Cancel download', danger: true, run: () => setConfirm({ job, action: 'cancel' }) },
    ]
    if (itemId && (job.state === 'requires_browser' || (job.source === 'browser' && job.state !== 'completed'))) return [
      { label: 'Download via browser', run: () => setBrowser(job) },
      { label: 'Open in browser', run: () => void run(() => library.openLink(itemId)) },
      { label: 'Copy link', run: () => void run(async () => navigator.clipboard.writeText(await library.originalUrl(itemId)), 'Link copied.') },
    ]
    if (itemId && latest.get(itemId)?.id === job.id && !completed.has(itemId) && (job.state === 'interrupted' || job.state === 'failed')) return [
      { label: 'Retry download', run: () => void run(async () => {
        const result = await transfers.start(itemId, 'retry')
        if (!result.started) setNotice('This link is no longer eligible for retry.')
      }) },
    ]
    return []
  }

  function rows(list: Job[]) {
    return <ul className="plain-list transfer-list">
      {list.map((job) => {
        const menu = actions(job)
        return <li className="transfer-row" key={job.id}>
          <div className="transfer-description">
            <div className="transfer-title">
              <span className="truncate" title={job.filename ?? job.label}>{job.filename ?? job.label}</span>
              <span className={`small ${job.state === 'completed' && !job.missing ? 'success-text' : 'muted'}`}>
                {job.missing ? 'File missing' : stateLabel[job.state]}
              </span>
            </div>
            <p className="small muted truncate" title={job.filename ? `${job.label} - ${job.host}` : job.host}>
              {job.filename && <>{job.label} &middot; </>}{job.host}
              {job.source === 'browser' && <> &middot; Browser handoff</>}
              {!job.itemId && <> &middot; Link removed</>}
            </p>
            {job.state === 'completed' && job.finishedAt && (
              <p className="small muted">{formatBytes(job.downloadedBytes)} &middot; <time dateTime={job.finishedAt}>{formatDateTime(job.finishedAt)}</time></p>
            )}
            {job.message && <p className="small muted">{job.message}</p>}
            {job.source === 'browser' && job.state === 'paused' && <p className="small muted">Resume in your browser.</p>}
            {(job.state === 'downloading' || job.state === 'paused') && <div className="transfer-progress">
              <progress aria-label={`Progress for ${job.label}`} value={job.totalBytes === null ? undefined : job.downloadedBytes}
                max={job.totalBytes || 1} />
              <span className="small muted">{formatBytes(job.downloadedBytes)}
                {job.totalBytes !== null ? ` of ${formatBytes(job.totalBytes)}` : ' (unknown total)'}
              </span>
            </div>}
          </div>
          {job.state === 'completed' && !job.missing && <div className="transfer-actions">
            <button className="button" type="button" onClick={() => setConfirm({ job, action: 'open' })}>
              <ExternalLink size={15} aria-hidden="true" /> Open file
            </button>
            <button className="button" type="button" onClick={() => void run(() => transfers.reveal(job.id))}>
              <FolderOpen size={16} aria-hidden="true" /> Reveal
            </button>
          </div>}
          {menu.length > 0 && <Actions label={`Actions for ${job.label}`} items={menu} />}
        </li>
      })}
    </ul>
  }

  return <>
    <header className="page-header">
      <div><h1>{completedPage ? 'Completed' : 'Downloads'}</h1>
        <p>{completedPage ? 'Downloaded files and their transfer history.' : 'Transfers you started from your batches.'}</p></div>
      {completedPage && shown.length > 0 && <button type="button" className="button" onClick={refresh}>Refresh files</button>}
    </header>
    {(error || problem) && <p className="error" role="alert">{problem || error}</p>}
    <p className="operation-status" role="status">{notice}</p>
    {!jobs && !error && <p className="muted" role="status">Loading transfers...</p>}
    {jobs && shown.length === 0 && <EmptyState icon={completedPage ? <Archive size={22} /> : <Download size={22} />}
      title={completedPage ? 'No completed downloads' : 'No downloads yet'}>
      <p>{completedPage ? 'Completed files will appear here.' : 'Start a download from a saved link in Batches.'}</p>
    </EmptyState>}
    {active.length > 0 && <section className="transfer-section"><h2>In queue</h2>{rows(active)}</section>}
    {previous.length > 0 && <section className="transfer-section">
      {!completedPage && <h2>Recent attempts</h2>}{rows(previous)}
    </section>}
    {browser?.itemId && <BrowserFallback itemId={browser.itemId} label={browser.label}
      onOpen={() => setNotice('Waiting for a matching Chrome or Edge download.')} onClose={() => setBrowser(undefined)} />}
    {confirm && <Confirm
      title={confirm.action === 'open' ? 'Open downloaded file?' : 'Cancel download?'}
      action={confirm.action === 'open' ? 'Open file' : 'Cancel download'} danger={confirm.action === 'cancel'}
      onClose={() => setConfirm(undefined)}
      onConfirm={async () => {
        if (confirm.action === 'open') await transfers.openFile(confirm.job.id)
        else await transfers.cancel(confirm.job.id)
        await refresh()
      }}>
      {confirm.action === 'open'
        ? <p>Open <strong>{confirm.job.filename}</strong> with the system default? Only open files you trust.</p>
        : <p>Discard this partial download? The saved link and previous files stay in place.</p>}
    </Confirm>}
  </>
}
