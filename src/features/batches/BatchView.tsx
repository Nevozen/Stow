import { ArrowLeft, Check, Download, File, Grid2X2, KeyRound, Link2, List, Pencil, Plus, Search, X } from 'lucide-react'
import { listen } from '@tauri-apps/api/event'
import { useCallback, useEffect, useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, EmptyState, IconButton, SearchBox } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { counted, formatBytes } from '../../lib/format.ts'
import { faultMessage, library } from '../../lib/library.ts'
import type { Batch, BatchDetail, Item, Layout } from '../../lib/models.ts'
import { changeSelection } from '../../lib/selection.ts'
import { itemJobs, keepsPart, nonterminal, stateLabel, transfers } from '../../lib/transfers.ts'
import type { Intent, Job, Preview, Priority } from '../../lib/transfers.ts'
import { useLoad } from '../../lib/useLoad.ts'
import { BrowserFallback } from '../downloads/BrowserHandoff.tsx'
import { PauseRestart, SaveTo, needsPauseConfirm } from '../downloads/transferUi.tsx'
import { AddLink, RenameLink } from './LinkDialogs.tsx'
import { BulkPaste } from './BulkPaste.tsx'

interface Props {
  id: string
  renameInitially: boolean
  layout: Layout
  onLayout: (layout: Layout) => Promise<void>
  onBack: () => void
  jobs: Job[]
  refreshJobs: () => Promise<void>
  transferError: string
}

export function BatchView(props: Props) {
  const load = useCallback(() => library.detail(props.id), [props.id])
  const { data, error, reload } = useLoad(load)
  useEffect(() => {
    const subscription = listen<{ id: string; batchId: string }>('stow-browser-saved', ({ payload }) => {
      if (payload.batchId === props.id) void reload()
    }).catch(() => undefined)
    return () => { void subscription.then((unlisten) => unlisten?.()) }
  }, [props.id, reload])
  return (
    <>
      <button className="button quiet back-button" type="button" onClick={props.onBack}>
        <ArrowLeft size={16} aria-hidden="true" /> Batches
      </button>
      {error && <div className="inline-alert">
        <p role="alert" className="error">{error}</p><button type="button" className="button" onClick={reload}>Try again</button>
      </div>}
      {data ? <BatchContent {...props} detail={data} reload={reload} /> : !error && <p role="status" className="muted">Opening batch...</p>}
    </>
  )
}

function BatchContent({ detail, layout, onLayout, renameInitially, onBack, reload, jobs, refreshJobs, transferError }: Props & {
  detail: BatchDetail
  reload: () => Promise<void>
}) {
  const { batch, items } = detail
  const [renaming, setRenaming] = useState(renameInitially)
  const [modal, setModal] = useState<'add' | 'bulk' | 'delete' | { edit: Item } | { remove: Item } | { cancel: Job } | { pause: Job } | { preview: Preview }>()
  const [search, setSearch] = useState('')
  const [selected, setSelected] = useState(new Set<string>())
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [savingLayout, setSavingLayout] = useState(false)
  const [watchJob, setWatchJob] = useState<string | null>(null)
  const [browserItem, setBrowserItem] = useState<Item>()
  const [startPriority, setStartPriority] = useState<Priority>('normal')
  const [startFolder, setStartFolder] = useState<string | null>(null)
  const term = search.trim().toLowerCase()
  const visible = items.filter((item) => item.displayLabel.toLowerCase().includes(term) || item.host.toLowerCase().includes(term))
  const visibleIds = visible.map(({ id }) => id)
  const visibleCount = visibleIds.filter((id) => selected.has(id)).length
  const allChecked = visible.length > 0 && visibleCount === visible.length
  const positions = new Map(items.map((item, index) => [item.id, index]))
  const { latest, completed } = itemJobs(jobs)
  const completeCount = items.filter(({ id }) => completed.has(id)).length
  const browserJob = jobs.find((job) => job.id === watchJob && job.state === 'requires_browser')
  const fallbackItem = browserItem ?? items.find(({ id }) => id === browserJob?.itemId)

  async function perform(action: () => Promise<void>, message = '') {
    setError('')
    setNotice('')
    try {
      await action()
      if (message) setNotice(message)
    } catch (error) {
      setError(faultMessage(error))
    }
  }

  async function start(item: Item, intent: Intent) {
    const result = await transfers.start(item.id, intent)
    setWatchJob(result.jobId)
    await refreshJobs()
    setNotice(result.started ? 'Download requested.' : 'This link is not eligible for that action.')
  }

  async function preview(ids: string[] | null) {
    await perform(async () => {
      const result = await transfers.preview(batch.id, ids)
      if (result.ids.length === 0) setNotice('No eligible links. Active, completed, and retry-only links are skipped.')
      else {
        setStartPriority('normal')
        setStartFolder(null)
        setModal({ preview: result })
      }
    })
  }

  function transferActions(item: Item, job?: Job): Action[] {
    if (!job || !nonterminal(job)) {
      if (job?.state === 'requires_browser' || (job?.source === 'browser' && job.state !== 'completed')) {
        return [{ label: 'Download via browser', run: () => setBrowserItem(item) }]
      }
      if (completed.has(item.id)) return [{ label: 'Download again', run: () => void perform(() => start(item, 'redownload')) }]
      if (job && keepsPart(job)) {
        return [
          { label: 'Resume download', run: () => void perform(async () => { await transfers.resume(job.id); await refreshJobs() }) },
          { label: 'Start over', danger: true, run: () => void perform(() => start(item, 'retry')) },
        ]
      }
      if (job?.state === 'interrupted' || job?.state === 'failed') return [{ label: 'Retry download', run: () => void perform(() => start(item, 'retry')) }]
      return []
    }
    return [
      ...(job.canPause ? [{ label: 'Pause', run: () => needsPauseConfirm(job) ? setModal({ pause: job }) : void perform(async () => { await transfers.pause(job.id); await refreshJobs() }) }] : []),
      ...(job.canResume ? [{ label: 'Resume', run: () => void perform(async () => { await transfers.resume(job.id); await refreshJobs() }) }] : []),
      { label: 'Cancel download', danger: true, run: () => setModal({ cancel: job }) },
    ]
  }

  return (
    <>
      <header className="page-header batch-header">
        <div className="batch-heading">
          {renaming ? <BatchName batch={batch} onClose={() => setRenaming(false)} onSave={reload} /> : (
            <div className="title-with-action">
              <h1 className="truncate" title={batch.name}>{batch.name}</h1>
              <IconButton label="Rename batch" onClick={() => setRenaming(true)}><Pencil size={16} aria-hidden="true" /></IconButton>
            </div>
          )}
          <p>{counted(batch.itemCount, 'link')} &middot; {completeCount} completed</p>
        </div>
        <Actions label="Batch actions" items={[{ label: 'Delete batch', danger: true, run: () => setModal('delete') }]} />
      </header>

      <div className="toolbar batch-toolbar">
        <button type="button" className="button primary" onClick={() => setModal('add')}>
          <Plus size={17} aria-hidden="true" /> Add link
        </button>
        {items.length > 0 && <SearchBox label="Search links" value={search} onChange={setSearch} />}
        {items.length > 0 && <button type="button" className="button" onClick={() => void preview(null)}>Download all</button>}
        <div className="view-switch" role="group" aria-label="Batch layout">
          {(['list', 'grid'] as const).map((choice) => (
            <IconButton key={choice} label={choice === 'list' ? 'List view' : 'Grid view'} disabled={savingLayout} aria-pressed={layout === choice}
              onClick={async () => {
                setSavingLayout(true)
                await perform(() => onLayout(choice))
                setSavingLayout(false)
              }}>
              {choice === 'list' ? <List size={17} aria-hidden="true" /> : <Grid2X2 size={16} aria-hidden="true" />}
            </IconButton>
          ))}
        </div>
      </div>
      {error && <p role="alert" className="error">{error}</p>}
      {transferError && <p role="alert" className="error">{transferError}</p>}
      <p className="operation-status" role="status">{notice}</p>
      {items.length === 0 ? (
        <EmptyState icon={<Link2 size={22} />} title="No links in this batch">
          <p>Add a direct file URL or a share link. Stow keeps it here until you need it.</p>
        </EmptyState>
      ) : visible.length === 0 ? (
        <EmptyState icon={<Search size={22} />} title="No matching links">
          <button type="button" className="button quiet" onClick={() => setSearch('')}>Clear search</button>
        </EmptyState>
      ) : (
        <div className={`link-collection ${layout === 'grid' ? 'card-layout' : 'list-layout'}`}>
          <div className="link-columns table-heading">
            <input type="checkbox" aria-label="Select visible links" checked={allChecked}
              ref={(node) => { if (node) node.indeterminate = visibleCount > 0 && !allChecked }}
              onChange={(event) => setSelected(changeSelection(selected, visibleIds, event.target.checked))} />
            <span>{layout === 'grid' ? 'Select visible links' : 'Name'}</span>
            {layout === 'list' && <><span className="item-host">Host</span><span>Size</span><span>State</span><span /></>}
          </div>
          <ul className="plain-list link-list">
            {visible.map((item) => {
              const job = latest.get(item.id)
              const canStart = !job || job.state === 'canceled' && !completed.has(item.id)
              const size = job?.totalBytes ?? item.knownSizeBytes
              return (
              <li className="link-row link-columns" key={item.id}>
                <input type="checkbox" aria-label={`Select ${item.displayLabel}`} checked={selected.has(item.id)}
                  onChange={(event) => setSelected(changeSelection(selected, [item.id], event.target.checked))} />
                <div className="item-name">
                  <File className="file-icon" size={18} aria-hidden="true" />
                  <div className="item-label">
                    <span className="truncate" title={item.displayLabel}>{item.displayLabel}
                      {item.hasSession && (
                        <span className="session-icon" role="img" aria-label="Saved browser session"
                          title="Saved browser session — downloads without opening the browser">
                          <KeyRound size={12} aria-hidden="true" />
                        </span>
                      )}
                    </span>
                    <small className="item-subtitle truncate muted">{item.host}</small>
                  </div>
                </div>
                <span className="item-host small muted truncate" title={item.host}>{item.host}</span>
                <span className="item-size small muted" aria-label={size === null ? 'Unknown size' : undefined}>
                  {size === null ? <>&mdash;</> : formatBytes(size)}
                </span>
                <span className={`item-state small ${job?.state === 'completed' && !job.missing ? 'success-text' : 'muted'}`} title={job?.message ?? undefined}>
                  {job?.missing ? 'File missing' : job ? stateLabel[job.state] : 'Saved'}
                  {job?.state === 'downloading' && <small className="item-progress">{formatBytes(job.downloadedBytes)}</small>}
                  {completed.has(item.id) && job?.state !== 'completed' && <small className="item-progress success-text">Previously completed</small>}
                </span>
                <div className="item-actions">
                  {canStart && <IconButton label={`Download ${item.displayLabel}`} onClick={() => void perform(() => start(item, 'start'))}>
                    <Download size={16} aria-hidden="true" />
                  </IconButton>}
                  <Actions label={`Actions for ${item.displayLabel}`} items={[
                    ...transferActions(item, job),
                    { label: 'Edit label', run: () => setModal({ edit: item }) },
                    { label: 'Copy link', run: () => void perform(async () => {
                      const url = await library.originalUrl(item.id)
                      await navigator.clipboard.writeText(url)
                    }, 'Link copied.') },
                    { label: 'Open in browser', run: () => void perform(() => library.openLink(item.id)) },
                    ...(item.hasSession ? [{ label: 'Forget saved session', run: () => void perform(async () => {
                      await library.forgetSessions(item.id)
                      await reload()
                    }, 'Session forgotten.') }] : []),
                    { label: 'Move up', disabled: positions.get(item.id) === 0,
                      run: () => void perform(async () => { await library.moveLink(item.id, 'up'); await reload() }, 'Link moved up.') },
                    { label: 'Move down', disabled: positions.get(item.id) === items.length - 1,
                      run: () => void perform(async () => { await library.moveLink(item.id, 'down'); await reload() }, 'Link moved down.') },
                    { label: 'Remove link', danger: true, run: () => setModal({ remove: item }) },
                  ]} />
                </div>
              </li>
              )
            })}
          </ul>
        </div>
      )}
      {selected.size > 0 && <div className="selection-bar">
        <strong>{selected.size} selected</strong>
        <div className="selection-actions">
          <button type="button" className="button quiet" onClick={() => setSelected(new Set())}>Clear selection</button>
          <button type="button" className="button primary" onClick={() => void preview([...selected])}>Download selected</button>
        </div>
      </div>}
      {modal === 'add' && <AddLink batchId={batch.id} onClose={() => setModal(undefined)} onBulk={() => setModal('bulk')}
        onSaved={async (item, download) => {
          await reload()
          if (download) {
            try {
              await start(item, 'start')
            } catch (problem) {
              setError(`Link saved. ${faultMessage(problem, 'Download could not start.')}`)
            }
          } else setNotice('Link saved to batch.')
        }} />}
      {modal === 'bulk' && <BulkPaste batchId={batch.id} onClose={() => setModal(undefined)}
        onSaved={async (added, skipped) => {
          await reload()
          setNotice(`${counted(added, 'link')} saved${skipped ? `; ${skipped} skipped` : ''}.`)
        }} />}
      {!modal && fallbackItem && <BrowserFallback itemId={fallbackItem.id} label={fallbackItem.displayLabel}
        onOpen={() => setNotice('Waiting for a matching browser download.')}
        onClose={() => { setWatchJob(null); setBrowserItem(undefined) }} />}
      {modal === 'delete' && <Confirm title="Delete batch?" action="Delete batch" danger onClose={() => setModal(undefined)}
        onConfirm={async () => { await library.deleteBatch(batch.id, true); onBack() }}>
        <p>This removes <strong>{batch.name}</strong> and its {counted(batch.itemCount, 'saved link')} from Stow. It does not delete downloaded files.</p>
      </Confirm>}
      {modal && typeof modal === 'object' && 'edit' in modal && <RenameLink item={modal.edit} onClose={() => setModal(undefined)} onSaved={reload} />}
      {modal && typeof modal === 'object' && 'remove' in modal && <Confirm title="Remove link?" action="Remove link" danger onClose={() => setModal(undefined)}
        onConfirm={async () => {
          await library.removeLink(modal.remove.id)
          setSelected((current) => changeSelection(current, [modal.remove.id], false))
          await reload()
        }}>
        <p>Remove <strong>{modal.remove.displayLabel}</strong> from the batch? Any downloaded files stay on disk.</p>
      </Confirm>}
      {modal && typeof modal === 'object' && 'pause' in modal && <PauseRestart job={modal.pause}
        onClose={() => setModal(undefined)} onConfirm={async () => { await transfers.pause(modal.pause.id); await refreshJobs() }} />}
      {modal && typeof modal === 'object' && 'cancel' in modal && <Confirm title="Cancel download?" action="Cancel download" danger
        onClose={() => setModal(undefined)} onConfirm={async () => { await transfers.cancel(modal.cancel.id); await refreshJobs() }}>
        <p>This stops the transfer and discards its partial file. The saved link and previous files stay in place.</p>
      </Confirm>}
      {modal && typeof modal === 'object' && 'preview' in modal && <Confirm title="Start downloads?" action="Start downloads"
        onClose={() => setModal(undefined)} onConfirm={async () => {
          const result = await transfers.startBatch(batch.id, modal.preview.ids, startPriority, startFolder)
          await refreshJobs()
          setNotice(`${counted(result.started, 'download')} requested${result.skipped ? `; ${result.skipped} skipped` : ''}.`)
        }}>
        <p>{counted(modal.preview.ids.length, 'eligible link')}. Known total: {formatBytes(modal.preview.knownBytes)}.</p>
        <label className="offer-field">Priority
          <select aria-label="Priority" value={startPriority}
            onChange={(event) => setStartPriority(event.target.value as Priority)}>
            <option value="high">High</option>
            <option value="normal">Normal</option>
            <option value="low">Low</option>
          </select>
        </label>
        <SaveTo folder={startFolder} onChange={setStartFolder} />
        {modal.preview.knownBytes > 0 && <p className="muted small">Known sizes come from previous attempts and may change.</p>}
        {modal.preview.unknownCount > 0 && <p className="warning-text">{counted(modal.preview.unknownCount, 'link')} with unknown size.</p>}
        {modal.preview.skipped > 0 && <p className="muted">{counted(modal.preview.skipped, 'link')} skipped.</p>}
      </Confirm>}
    </>
  )
}

function BatchName({ batch, onClose, onSave }: { batch: Batch; onClose: () => void; onSave: () => Promise<void> }) {
  const [name, setName] = useState(batch.name)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  return (
    <form className="name-form" onSubmit={async (event) => {
      event.preventDefault()
      setBusy(true)
      try {
        if (name !== batch.name) {
          await library.renameBatch(batch.id, name)
          await onSave()
        }
        onClose()
      } catch (error) {
        setError(faultMessage(error))
      } finally {
        setBusy(false)
      }
    }} onKeyDown={(event) => {
      if (event.key === 'Escape' && !busy) { event.preventDefault(); onClose() }
    }}>
      <div className="name-editor">
        <input value={name} onChange={(event) => setName(event.target.value)} aria-label="Batch name"
          onFocus={(event) => event.target.select()} autoFocus disabled={busy} />
        <IconButton type="submit" label="Save batch name" disabled={busy}><Check size={17} aria-hidden="true" /></IconButton>
        <IconButton label="Cancel rename" onClick={onClose} disabled={busy}><X size={17} aria-hidden="true" /></IconButton>
      </div>
      {error && <p role="alert" className="error">{error}</p>}
    </form>
  )
}
