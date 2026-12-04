import { ArrowDownWideNarrow, ArrowUpNarrowWide, Ban, Download, FolderOpen, Gauge, PauseCircle, PlayCircle, Trash2 } from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { EmptyState, IconButton, SearchBox, SegmentedControl } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { formatBytes, formatSpeed } from '../../lib/format.ts'
import { faultMessage, library } from '../../lib/library.ts'
import type { Settings } from '../../lib/models.ts'
import { SORT_KEYS, sortJobs } from '../../lib/sort.ts'
import type { SortChoice, SortKey } from '../../lib/sort.ts'
import { itemJobs, keepsPart, nonterminal, transfers } from '../../lib/transfers.ts'
import type { Job, StartingDownload } from '../../lib/transfers.ts'
import { BrowserFallback } from './BrowserHandoff.tsx'
import { CompletedRow, useCompletedRows } from './CompletedRow.tsx'
import { StartingRow, TransferRow } from './TransferRow.tsx'
import type { RowHandlers } from './TransferRow.tsx'
import { CustomLimit, PauseRestart, RenameFile, SPEED_PRESETS, SpeedChart, SpeedGauge, needsPauseConfirm, stopped } from './transferUi.tsx'

type Filter = 'all' | 'active' | 'paused' | 'completed' | 'stopped'

type Confirmation =
  | { kind: 'cancel'; job: Job }
  | { kind: 'pause'; job: Job }
  | { kind: 'pauseAll'; restarting: number }
  | { kind: 'clear'; count: number }
  | { kind: 'clearCompleted'; count: number }
  | { kind: 'rename'; job: Job }
  | { kind: 'startOver'; job: Job }
  | { kind: 'removeKept'; job: Job }

const SORT_STORAGE = 'stow:downloads-sort'

function loadSort(): SortChoice {
  try {
    const saved = JSON.parse(localStorage.getItem(SORT_STORAGE) ?? '') as Partial<SortChoice>
    if (saved && SORT_KEYS.some(({ value }) => value === saved.key)
      && (saved.direction === 'asc' || saved.direction === 'desc')) {
      return saved as SortChoice
    }
  } catch { /* fall through to the default */ }
  return { key: 'added', direction: 'desc' }
}

const PRIORITIES: readonly { value: Job['priority']; label: string }[] = [
  { value: 'high', label: 'High' },
  { value: 'normal', label: 'Normal' },
  { value: 'low', label: 'Low' },
]

export interface DownloadPageProps {
  jobs: Job[] | null
  /** Browser downloads Stow accepted that it is still opening. */
  starting: StartingDownload[]
  error: string
  refresh: () => Promise<void>
  settings: Settings
  onSpeedLimit: (value: number | null) => Promise<void>
}

export function useRunner(refresh: () => Promise<void>) {
  const [notice, setNotice] = useState('')
  const [problem, setProblem] = useState('')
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
  return { notice, problem, run, setNotice, setProblem }
}

const FILTERS: readonly { value: Filter; label: string }[] = [
  { value: 'all', label: 'All' },
  { value: 'active', label: 'Active' },
  { value: 'paused', label: 'Paused' },
  { value: 'completed', label: 'Completed' },
  { value: 'stopped', label: 'Stopped' },
]

/** Ring buffer of aggregate speed samples (~500 ms cadence while active → ~60 s). */
const speedHistory: number[] = []

export function DownloadsPage({ jobs, starting, error, refresh, settings, onSpeedLimit }: DownloadPageProps) {
  const { notice, problem, run, setNotice, setProblem } = useRunner(refresh)
  const completedRows = useCompletedRows({ run, refresh, setNotice })
  const [filter, setFilter] = useState<Filter>('all')
  const [search, setSearch] = useState('')
  const [confirm, setConfirm] = useState<Confirmation>()
  const [browser, setBrowser] = useState<Job>()
  const [limitBusy, setLimitBusy] = useState(false)
  const [sort, setSort] = useState<SortChoice>(loadSort)
  const { latest, completed } = itemJobs(jobs ?? [])

  function updateSort(next: SortChoice) {
    setSort(next)
    localStorage.setItem(SORT_STORAGE, JSON.stringify(next))
  }

  const all = jobs ?? []
  const byState = (states: Filter) =>
    states === 'all' ? all
      : states === 'active' ? all.filter((job) => job.state === 'downloading' || job.state === 'queued')
      : states === 'paused' ? all.filter((job) => job.state === 'paused')
      : states === 'completed' ? all.filter((job) => job.state === 'completed')
      : all.filter(stopped)
  const term = search.trim().toLowerCase()
  const shown = sortJobs(byState(filter).filter((job) =>
    !term
    || (job.filename ?? '').toLowerCase().includes(term)
    || job.label.toLowerCase().includes(term)
    || job.host.toLowerCase().includes(term)), sort)
  const startingShown = filter === 'all' || filter === 'active'
    ? starting.filter((download) => !term || download.name.toLowerCase().includes(term) || download.host.toLowerCase().includes(term))
    : []
  const downloading = all.filter((job) => job.state === 'downloading')
  const queued = all.filter((job) => job.state === 'queued')
  const pausedCount = all.filter((job) => job.state === 'paused').length
  const resumableCount = all.filter((job) => job.canResume).length
  const pausable = all.filter((job) => job.canPause)
  const restartCount = pausable.filter(needsPauseConfirm).length
  const stoppedCount = byState('stopped').length
  const completedCount = byState('completed').length
  const totalSpeed = downloading.reduce((sum, job) => sum + (job.speedBytes ?? 0), 0)

  useEffect(() => {
    speedHistory.push(totalSpeed)
    if (speedHistory.length > 120) speedHistory.splice(0, speedHistory.length - 120)
  }, [jobs, totalSpeed])
  const [speedValue, speedUnit] = formatSpeed(totalSpeed).split(' ')

  const activity = [
    starting.length > 0 ? `${starting.length} starting` : '',
    downloading.length > 0 ? `${downloading.length} downloading` : '',
    queued.length > 0 ? `${queued.length} queued` : '',
    pausedCount > 0 ? `${pausedCount} paused` : '',
    totalSpeed > 0 ? formatSpeed(totalSpeed) : '',
  ].filter(Boolean).join(' · ')
  const summary = activity || 'Transfers and finished files.'

  function menu(job: Job): Action[] {
    const itemId = job.itemId
    const items: Action[] = []
    if (job.canPause) items.push({ label: 'Pause', run: () => handlers.onPause(job) })
    if (job.canResume) items.push({ label: 'Resume', run: () => handlers.onResume(job) })
    if (handlers.canRetry(job)) items.push({ label: keepsPart(job) ? 'Start over' : 'Retry', run: () => handlers.onRetry(job) })
    if (job.source === 'http' && nonterminal(job)) {
      for (const { value, label } of PRIORITIES) {
        items.push({ label, checked: job.priority === value, run: () => void run(() => transfers.setPriority(job.id, value)) })
      }
      items.push({ label: 'Rename…', run: () => setConfirm({ kind: 'rename', job }) })
    }
    items.push({ label: 'Open download folder', run: () => void run(() => transfers.openFolder()) })
    if (itemId) {
      items.push(
        { label: 'Copy link', run: () => void run(async () => navigator.clipboard.writeText(await library.originalUrl(itemId)), 'Link copied.') },
        { label: 'Open in browser', run: () => void run(() => library.openLink(itemId)) },
      )
      if (job.state === 'requires_browser' || (job.source === 'browser' && job.state !== 'completed')) {
        items.push({ label: 'Download via browser', run: () => setBrowser(job) })
      }
    }
    if (nonterminal(job)) items.push({ label: 'Cancel download', danger: true, run: () => handlers.onCancel(job) })
    if (stopped(job)) {
      items.push({
        label: 'Remove from list', danger: true,
        run: () => keepsPart(job) ? setConfirm({ kind: 'removeKept', job }) : void run(() => transfers.remove([job.id])),
      })
    }
    return items
  }

  const handlers: RowHandlers = {
    menu,
    canRetry: (job) =>
      !!job.itemId && latest.get(job.itemId)?.id === job.id && !completed.has(job.itemId)
      && (job.state === 'interrupted' || job.state === 'failed'),
    onPause: (job) =>
      needsPauseConfirm(job)
        ? setConfirm({ kind: 'pause', job })
        : void run(() => transfers.pause(job.id)),
    onResume: (job) => void run(() => transfers.resume(job.id)),
    onRetry: (job) => keepsPart(job) ? setConfirm({ kind: 'startOver', job }) : void retry(job),
    onCancel: (job) => setConfirm({ kind: 'cancel', job }),
  }

  async function retry(job: Job) {
    await run(async () => {
      const result = await transfers.start(job.itemId!, 'retry')
      if (!result.started) setNotice('This link is no longer eligible for retry.')
    })
  }

  async function applyLimit(value: number | null) {
    setLimitBusy(true)
    try {
      await onSpeedLimit(value)
    } catch (problem) {
      setProblem(faultMessage(problem))
    } finally {
      setLimitBusy(false)
    }
  }

  return (
    <>
      <header className="page-header">
        <div><h1>Downloads</h1><p>{summary}</p></div>
      </header>
      {(error || problem) && <p className="error" role="alert">{problem || error}</p>}
      {notice && <p className="operation-status" role="status">{notice}</p>}
      <section className="bento" aria-label="Download overview">
        <div className="card speed-card">
          <p className="card-label">Current speed</p>
          <p className="metric">{speedValue}<span className="metric-unit">{speedUnit}</span></p>
          {downloading.length === 0 ? (
            <>
              <SpeedChart samples={[0]} label="Download speed is idle" />
              <p className="gauge-legend" role="status">Idle</p>
            </>
          ) : (
            <SpeedChart samples={speedHistory}
              label={`Download speed over the last 60 seconds, currently ${formatSpeed(totalSpeed)}`} />
          )}
        </div>
        <div className="card gauge-card">
          <p className="card-label">Speed limit</p>
          <SpeedGauge speed={totalSpeed} limit={settings.speedLimit} />
          <SpeedLimitPill limit={settings.speedLimit} busy={limitBusy} onApply={applyLimit} />
        </div>
        <div className="card queue-card">
          <p className="card-label">Queue</p>
          <ul className="queue-counts">
            <li><span className="dot downloading" aria-hidden="true" />Downloading<strong>{downloading.length}</strong></li>
            <li><span className="dot queued" aria-hidden="true" />Queued<strong>{queued.length}</strong></li>
            <li><span className="dot paused" aria-hidden="true" />Paused<strong>{pausedCount}</strong></li>
            <li><span className="dot completed" aria-hidden="true" />Completed<strong>{completedCount}</strong></li>
            <li><span className="dot stopped" aria-hidden="true" />Stopped<strong>{stoppedCount}</strong></li>
          </ul>
          <div className="queue-actions">
            <button type="button" className="button" disabled={pausable.length === 0}
              onClick={() => restartCount > 0 ? setConfirm({ kind: 'pauseAll', restarting: restartCount }) : void run(() => transfers.pauseAll())}>
              <PauseCircle size={15} aria-hidden="true" /> Pause all
            </button>
            <button type="button" className="button" disabled={resumableCount === 0}
              onClick={() => void run(() => transfers.resumeAll())}>
              <PlayCircle size={15} aria-hidden="true" /> Resume all
            </button>
          </div>
        </div>
      </section>
      <section className="card transfers-card" aria-label="Transfers">
        <div className="card-header">
          <h2>Transfers</h2>
          <div className="header-actions">
            <IconButton label="Open download folder" className="round"
              onClick={() => void run(() => transfers.openFolder())}>
              <FolderOpen size={16} aria-hidden="true" />
            </IconButton>
            {stoppedCount > 0 && (
              <button type="button" className="button" onClick={() => setConfirm({ kind: 'clear', count: stoppedCount })}>
                <Trash2 size={15} aria-hidden="true" /> Clear stopped
              </button>
            )}
            {completedCount > 0 && (
              <button type="button" className="button" onClick={() => setConfirm({ kind: 'clearCompleted', count: completedCount })}>
                <Trash2 size={15} aria-hidden="true" /> Clear completed
              </button>
            )}
          </div>
        </div>
        <div className="toolbar transfer-toolbar">
          <SegmentedControl label="Filter downloads" value={filter} onChange={setFilter}
            options={FILTERS.map(({ value, label }) => ({
              value,
              label: <>{label} <span className="segment-count">{byState(value).length}</span></>,
            }))} />
          {all.length > 0 && <SearchBox label="Search downloads" value={search} onChange={setSearch} />}
          {all.length > 0 && (
            <div className="sort-control">
              <select aria-label="Sort downloads" value={sort.key}
                onChange={(event) => updateSort({ ...sort, key: event.target.value as SortKey })}>
                {SORT_KEYS.map(({ value, label }) => <option key={value} value={value}>{label}</option>)}
              </select>
              <IconButton label={sort.direction === 'asc' ? 'Sort ascending' : 'Sort descending'}
                onClick={() => updateSort({ ...sort, direction: sort.direction === 'asc' ? 'desc' : 'asc' })}>
                {sort.direction === 'asc'
                  ? <ArrowUpNarrowWide size={16} aria-hidden="true" />
                  : <ArrowDownWideNarrow size={16} aria-hidden="true" />}
              </IconButton>
            </div>
          )}
        </div>
        {!jobs && !error && <p className="muted" role="status">Loading transfers...</p>}
        {jobs && shown.length === 0 && startingShown.length === 0 && (
          <EmptyState icon={filter === 'paused' ? <PauseCircle size={22} /> : filter === 'stopped' ? <Ban size={22} /> : <Download size={22} />}
            title={filter === 'all' ? 'No downloads yet' : filter === 'active' ? 'Nothing active' : filter === 'paused' ? 'Nothing paused' : filter === 'completed' ? 'Nothing completed' : 'Nothing stopped'}>
            <p>{
              term ? 'No transfers match this search.'
              : filter === 'all' ? 'Start a download from a saved link in Batches or from your browser.'
              : filter === 'active' ? 'Queued and running transfers appear here.'
              : filter === 'paused' ? 'Paused transfers appear here.'
              : filter === 'completed' ? 'Finished files appear here.'
              : 'Failed, canceled, and interrupted transfers appear here.'
            }</p>
          </EmptyState>
        )}
        {(shown.length > 0 || startingShown.length > 0) && (
          <ul className="transfer-group">
            {startingShown.map((download) => <StartingRow key={download.id} download={download} />)}
            {shown.map((job) => job.state === 'completed'
              ? <CompletedRow key={job.id} job={job} menu={() => completedRows.menu(job)}
                  onOpen={() => completedRows.openRow(job)} onAskOpen={() => completedRows.askOpen(job)}
                  onReveal={() => completedRows.reveal(job)} />
              : <TransferRow key={job.id} job={job} handlers={handlers} />)}
          </ul>
        )}
      </section>
      {browser?.itemId && <BrowserFallback itemId={browser.itemId} label={browser.label}
        onOpen={() => setNotice('Waiting for a matching browser download.')} onClose={() => setBrowser(undefined)} />}
      {confirm?.kind === 'cancel' && (
        <Confirm title="Cancel download?" action="Cancel download" danger
          onClose={() => setConfirm(undefined)}
          onConfirm={async () => { await transfers.cancel(confirm.job.id); await refresh() }}>
          <p>Discard this partial download? The saved link and previous files stay in place.</p>
        </Confirm>
      )}
      {confirm?.kind === 'startOver' && (
        <Confirm title="Start over?" action="Start over" danger
          onClose={() => setConfirm(undefined)}
          onConfirm={async () => { await retry(confirm.job) }}>
          <p>Delete the {formatBytes(confirm.job.downloadedBytes)} already downloaded of <strong>{confirm.job.label}</strong> and download it again from the beginning? Resume continues from where it stopped instead.</p>
        </Confirm>
      )}
      {confirm?.kind === 'removeKept' && (
        <Confirm title="Remove from list?" action="Remove from list" danger
          onClose={() => setConfirm(undefined)}
          onConfirm={async () => { await transfers.remove([confirm.job.id]); await refresh() }}>
          <p>This also deletes the {formatBytes(confirm.job.downloadedBytes)} already downloaded of <strong>{confirm.job.label}</strong>, so it can&apos;t resume.</p>
        </Confirm>
      )}
      {confirm?.kind === 'pause' && (
        <PauseRestart job={confirm.job} onClose={() => setConfirm(undefined)}
          onConfirm={async () => { await transfers.pause(confirm.job.id); await refresh() }} />
      )}
      {confirm?.kind === 'pauseAll' && (
        <Confirm title="Pause all downloads?" action="Pause all" dismiss="Keep downloading"
          onClose={() => setConfirm(undefined)}
          onConfirm={async () => { await transfers.pauseAll(); await refresh() }}>
          <p><strong>{confirm.restarting === 1 ? 'One download' : `${confirm.restarting} downloads`}</strong>
            {' '}can&apos;t resume and will restart from the beginning.</p>
        </Confirm>
      )}
      {confirm?.kind === 'rename' && (
        <RenameFile job={confirm.job} onClose={() => setConfirm(undefined)}
          onSaved={() => { setConfirm(undefined); void refresh() }} />
      )}
      {confirm?.kind === 'clear' && (
        <Confirm title="Remove stopped transfers?" action="Remove from list" danger
          onClose={() => setConfirm(undefined)}
          onConfirm={async () => { await transfers.remove(byState('stopped').map((job) => job.id)); await refresh() }}>
          <p>Remove {confirm.count === 1 ? '1 stopped transfer' : `${confirm.count} stopped transfers`} from the list? Finished files and saved links stay in place; partly downloaded parts kept for Resume are deleted.</p>
        </Confirm>
      )}
      {confirm?.kind === 'clearCompleted' && (
        <Confirm title="Remove completed transfers?" action="Remove from list" danger
          onClose={() => setConfirm(undefined)}
          onConfirm={async () => { await transfers.remove(byState('completed').map((job) => job.id)); await refresh() }}>
          <p>Remove {confirm.count === 1 ? '1 completed transfer' : `${confirm.count} completed transfers`} from the list?
            Files stay on disk and their saved links become downloadable again.</p>
        </Confirm>
      )}
      {completedRows.dialogs}
    </>
  )
}

function SpeedLimitPill({ limit, busy, onApply }: {
  limit: number | null
  busy: boolean
  onApply: (value: number | null) => Promise<void>
}) {
  const id = useId()
  const popover = useRef<HTMLDivElement>(null)
  async function apply(value: number | null) {
    await onApply(value)
    popover.current?.hidePopover()
  }
  const options = [{ label: 'Unlimited', value: null }, ...SPEED_PRESETS.map((preset) => ({ label: preset.label, value: preset.value }))]
  return (
    <>
      <button type="button" className="button speed-pill" popoverTarget={id} disabled={busy}
        aria-label="Download speed limit" title="Download speed limit">
        <Gauge size={15} aria-hidden="true" /> {limit === null ? 'Unlimited' : formatSpeed(limit)}
      </button>
      <div ref={popover} id={id} className="menu-panel speed-panel" popover="auto" role="group" aria-label="Speed limit">
        {options.map((option) => (
          <button key={option.label} type="button" disabled={busy}
            className={option.value === limit ? 'selected' : undefined}
            onClick={() => void apply(option.value)}>
            {option.label}
          </button>
        ))}
        <CustomLimit busy={busy} onApply={(value) => apply(value)} />
      </div>
    </>
  )
}
