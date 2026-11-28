import { ArrowLeft, Check, File, Grid2X2, Link2, List, Pencil, Plus, Search, X } from 'lucide-react'
import { useCallback, useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, EmptyState, IconButton, SearchBox } from '../../components/controls.tsx'
import { counted, formatBytes } from '../../lib/format.ts'
import { faultMessage, library } from '../../lib/library.ts'
import type { Batch, BatchDetail, Item, Layout } from '../../lib/models.ts'
import { changeSelection } from '../../lib/selection.ts'
import { useLoad } from '../../lib/useLoad.ts'
import { AddLink, RenameLink } from './LinkDialogs.tsx'

interface Props {
  id: string
  renameInitially: boolean
  layout: Layout
  onLayout: (layout: Layout) => Promise<void>
  onBack: () => void
}

export function BatchView(props: Props) {
  const load = useCallback(() => library.detail(props.id), [props.id])
  const { data, error, reload } = useLoad(load)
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

function BatchContent({ detail, layout, onLayout, renameInitially, onBack, reload }: Props & {
  detail: BatchDetail
  reload: () => Promise<void>
}) {
  const { batch, items } = detail
  const [renaming, setRenaming] = useState(renameInitially)
  const [modal, setModal] = useState<'add' | 'delete' | { edit: Item } | { remove: Item }>()
  const [search, setSearch] = useState('')
  const [selected, setSelected] = useState(new Set<string>())
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [savingLayout, setSavingLayout] = useState(false)
  const term = search.trim().toLowerCase()
  const visible = items.filter((item) => item.displayLabel.toLowerCase().includes(term) || item.host.toLowerCase().includes(term))
  const visibleIds = visible.map(({ id }) => id)
  const visibleCount = visibleIds.filter((id) => selected.has(id)).length
  const allChecked = visible.length > 0 && visibleCount === visible.length
  const positions = new Map(items.map((item, index) => [item.id, index]))

  async function perform(action: () => Promise<void>, message = '') {
    setError('')
    setNotice('')
    try {
      await action()
      setNotice(message)
    } catch (error) {
      setError(faultMessage(error))
    }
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
          <p>{counted(batch.itemCount, 'link')}</p>
        </div>
        <Actions label="Batch actions" items={[{ label: 'Delete batch', danger: true, run: () => setModal('delete') }]} />
      </header>

      <div className="toolbar batch-toolbar">
        <button type="button" className="button primary" onClick={() => setModal('add')}>
          <Plus size={17} aria-hidden="true" /> Add link
        </button>
        {items.length > 0 && <SearchBox label="Search links" value={search} onChange={setSearch} />}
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
            {visible.map((item) => (
              <li className="link-row link-columns" key={item.id}>
                <input type="checkbox" aria-label={`Select ${item.displayLabel}`} checked={selected.has(item.id)}
                  onChange={(event) => setSelected(changeSelection(selected, [item.id], event.target.checked))} />
                <div className="item-name">
                  <File className="file-icon" size={18} aria-hidden="true" />
                  <div className="item-label">
                    <span className="truncate" title={item.displayLabel}>{item.displayLabel}</span>
                    <small className="item-subtitle truncate muted">{item.host}</small>
                  </div>
                </div>
                <span className="item-host small muted truncate" title={item.host}>{item.host}</span>
                <span className="item-size small muted" aria-label={item.knownSizeBytes === null ? 'Unknown size' : undefined}>
                  {item.knownSizeBytes === null ? <>&mdash;</> : formatBytes(item.knownSizeBytes)}
                </span>
                <span className="item-state small muted">Saved</span>
                <div className="item-actions">
                  <Actions label={`Actions for ${item.displayLabel}`} items={[
                    { label: 'Edit label', run: () => setModal({ edit: item }) },
                    { label: 'Copy link', run: () => void perform(async () => {
                      const url = await library.originalUrl(item.id)
                      await navigator.clipboard.writeText(url)
                    }, 'Link copied.') },
                    { label: 'Open in browser', run: () => void perform(() => library.openLink(item.id)) },
                    { label: 'Move up', disabled: positions.get(item.id) === 0,
                      run: () => void perform(async () => { await library.moveLink(item.id, 'up'); await reload() }, 'Link moved up.') },
                    { label: 'Move down', disabled: positions.get(item.id) === items.length - 1,
                      run: () => void perform(async () => { await library.moveLink(item.id, 'down'); await reload() }, 'Link moved down.') },
                    { label: 'Remove link', danger: true, run: () => setModal({ remove: item }) },
                  ]} />
                </div>
              </li>
            ))}
          </ul>
        </div>
      )}
      {selected.size > 0 && <div className="selection-bar">
        <strong>{selected.size} selected</strong>
        <button type="button" className="button quiet" onClick={() => setSelected(new Set())}>Clear selection</button>
      </div>}
      {modal === 'add' && <AddLink batchId={batch.id} onClose={() => setModal(undefined)}
        onSaved={async () => { await reload(); setNotice('Link saved to batch.') }} />}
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
