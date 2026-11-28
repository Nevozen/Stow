import { Archive, FolderClosed, Grid2X2, List, Plus, Search } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, EmptyState, IconButton, SearchBox } from '../../components/controls.tsx'
import type { Action } from '../../components/controls.tsx'
import { ContextMenu, rowMenuProps } from '../../components/ContextMenu.tsx'
import type { MenuState } from '../../components/ContextMenu.tsx'
import { counted, formatDay } from '../../lib/format.ts'
import { faultMessage, library } from '../../lib/library.ts'
import type { Batch, Layout } from '../../lib/models.ts'
import { useLoad } from '../../lib/useLoad.ts'

/** Data URLs already served for a thumbnail key, so revisiting doesn't refetch. */
const thumbnails = new Map<string, string>()

const COVER_TONES = ['var(--primary)', 'var(--purple)', 'var(--success)', 'var(--warning)', 'var(--danger)']

function coverTone(id: string): string {
  let hash = 0
  for (let index = 0; index < id.length; index += 1) hash = (hash * 31 + id.charCodeAt(index)) >>> 0
  return COVER_TONES[hash % COVER_TONES.length]
}

export function Overview({ completions, open, layout, onLayout }: {
  completions: number
  open: (id: string, rename?: boolean) => void
  layout: Layout
  onLayout: (layout: Layout) => Promise<void>
}) {
  const { data, error, reload } = useLoad(library.batches)
  const [search, setSearch] = useState('')
  const [creating, setCreating] = useState(false)
  const [problem, setProblem] = useState('')
  const [removing, setRemoving] = useState<Batch>()
  const [contextMenu, setContextMenu] = useState<MenuState>()
  const [savingLayout, setSavingLayout] = useState(false)
  const lastCompletions = useRef(completions)
  const filtered = data?.filter(({ name }) => name.toLowerCase().includes(search.trim().toLowerCase())) ?? []

  useEffect(() => {
    if (lastCompletions.current !== completions) {
      lastCompletions.current = completions
      void reload()
    }
  }, [completions, reload])

  async function perform(action: () => Promise<void>) {
    setProblem('')
    try {
      await action()
    } catch (error) {
      setProblem(faultMessage(error))
    }
  }

  async function create() {
    setCreating(true)
    setProblem('')
    try {
      const batch = await library.createBatch()
      open(batch.id, true)
    } catch (error) {
      setProblem(faultMessage(error))
    } finally {
      setCreating(false)
    }
  }

  function menu(batch: Batch): Action[] {
    const items: Action[] = [
      { label: 'Open', run: () => open(batch.id) },
      { label: 'Rename batch', run: () => open(batch.id, true) },
      { label: 'Set thumbnail…', run: () => void perform(async () => {
        if (await library.chooseBatchThumbnail(batch.id)) await reload()
      }) },
    ]
    if (batch.thumbnail) {
      items.push({ label: 'Remove thumbnail', run: () => void perform(async () => {
        if (batch.thumbnail) thumbnails.delete(batch.thumbnail)
        await library.removeBatchThumbnail(batch.id)
        await reload()
      }) })
    }
    items.push({ label: 'Delete batch', danger: true, run: () => setRemoving(batch) })
    return items
  }

  return (
    <>
      <header className="page-header">
        <div><h1>Batches</h1><p>Keep download links together, ready for later.</p></div>
        <div className="header-actions">
          {data && data.length > 0 && (
            <div className="view-switch" role="group" aria-label="Batches layout">
              {(['list', 'grid'] as const).map((choice) => (
                <IconButton key={choice} label={choice === 'list' ? 'List view' : 'Grid view'}
                  disabled={savingLayout} aria-pressed={layout === choice}
                  onClick={async () => {
                    setSavingLayout(true)
                    await perform(() => onLayout(choice))
                    setSavingLayout(false)
                  }}>
                  {choice === 'list' ? <List size={17} aria-hidden="true" /> : <Grid2X2 size={16} aria-hidden="true" />}
                </IconButton>
              ))}
            </div>
          )}
          {data && <button type="button" className="button primary" onClick={create} disabled={creating}>
            <Plus size={17} aria-hidden="true" /> New batch
          </button>}
        </div>
      </header>
      {error && <div className="inline-alert">
        <p className="error" role="alert">{error}</p>
        <button type="button" className="button" onClick={reload}>Try again</button>
      </div>}
      {problem && <p className="error" role="alert">{problem}</p>}
      {!data && !error && <p role="status" className="muted">Opening library...</p>}
      {data?.length === 0 && <EmptyState icon={<Archive size={22} />} title="No batches yet">
        <p>Create a batch to organize links without starting any downloads.</p>
      </EmptyState>}
      {data && data.length > 0 && <>
        <div className="toolbar"><SearchBox label="Search batches" value={search} onChange={setSearch} /></div>
        {filtered.length === 0 ? (
          <EmptyState icon={<Search size={22} />} title="No matching batches">
            <button type="button" className="button quiet" onClick={() => setSearch('')}>Clear search</button>
          </EmptyState>
        ) : layout === 'grid' ? (
          <ul className="batch-grid">
            {filtered.map((batch) => (
              <BatchCard key={batch.id} batch={batch} menu={() => menu(batch)}
                onOpen={() => open(batch.id)}
                menuProps={rowMenuProps(setContextMenu, () => menu(batch), batch.name)} />
            ))}
          </ul>
        ) : (
          <div className="collection">
            <div className="batch-columns table-heading" aria-hidden="true"><span>Name</span><span>Links</span><span>Updated</span></div>
            <ul className="plain-list">
              {filtered.map((batch) => (
                <li key={batch.id} className="batch-row batch-columns" tabIndex={0}
                  {...rowMenuProps(setContextMenu, () => menu(batch), batch.name)}>
                  <button type="button" className="row-link" onClick={() => open(batch.id)}>
                    <FolderClosed size={18} className="file-icon" aria-hidden="true" />
                    <span className="truncate" title={batch.name}>{batch.name}</span>
                  </button>
                  <span className="small muted">{counted(batch.itemCount, 'link')}<br />{batch.completedCount} completed</span>
                  <time dateTime={batch.updatedAt} className="small muted">{formatDay(batch.updatedAt)}</time>
                  <Actions label={`Actions for ${batch.name}`} items={menu(batch)} />
                </li>
              ))}
            </ul>
          </div>
        )}
      </>}
      {contextMenu && <ContextMenu {...contextMenu} onClose={() => setContextMenu(undefined)} />}
      {removing && <Confirm title="Delete batch?" action="Delete batch" danger onClose={() => setRemoving(undefined)}
        onConfirm={async () => { await library.deleteBatch(removing.id, true); await reload() }}>
        <p>This removes <strong>{removing.name}</strong> and its {counted(removing.itemCount, 'saved link')} from Stow. It does not delete downloaded files.</p>
      </Confirm>}
    </>
  )
}

function BatchCard({ batch, menu, menuProps, onOpen }: {
  batch: Batch
  menu: () => Action[]
  menuProps: ReturnType<typeof rowMenuProps>
  onOpen: () => void
}) {
  const key = batch.thumbnail
  const [cover, setCover] = useState<string | null>(null)
  useEffect(() => {
    if (!key || thumbnails.has(key)) return
    let stale = false
    void library.batchThumbnail(batch.id).then((url) => {
      if (url) {
        thumbnails.set(key, url)
        if (!stale) setCover(url)
      }
    }).catch(() => {})
    return () => { stale = true }
  }, [batch.id, key])
  const shown = key ? thumbnails.get(key) ?? cover : null

  const tone = coverTone(batch.id)
  const done = batch.itemCount > 0 ? batch.completedCount / batch.itemCount : 0
  return (
    <li className="batch-row batch-card" tabIndex={0} {...menuProps}>
      <button type="button" className="batch-cover" onClick={onOpen} aria-label={`Open ${batch.name}`} tabIndex={-1}>
        {shown ? (
          <img src={shown} alt="" />
        ) : (
          <span className="cover-placeholder" style={{ '--cover-tone': tone } as React.CSSProperties}>
            <FolderClosed size={26} aria-hidden="true" />
            <span className="cover-initial" aria-hidden="true">{batch.name.trim().charAt(0).toUpperCase() || 'B'}</span>
          </span>
        )}
      </button>
      <div className="batch-card-body">
        <button type="button" className="row-link card-name" onClick={onOpen}>
          <span className="truncate" title={batch.name}>{batch.name}</span>
        </button>
        <p className="small muted">{counted(batch.itemCount, 'link')} &middot; {batch.completedCount} completed</p>
        <progress aria-label={`${batch.completedCount} of ${batch.itemCount} links completed`}
          value={batch.completedCount} max={Math.max(batch.itemCount, 1)}
          className={done >= 1 ? 'done' : undefined} />
        <time dateTime={batch.updatedAt} className="small muted">{formatDay(batch.updatedAt)}</time>
      </div>
      <div className="row-actions">
        <Actions label={`Actions for ${batch.name}`} items={menu()} />
      </div>
    </li>
  )
}
