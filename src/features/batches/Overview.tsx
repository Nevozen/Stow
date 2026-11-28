import { Archive, FolderClosed, Plus, Search } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Actions, EmptyState, SearchBox } from '../../components/controls.tsx'
import { counted, formatDay } from '../../lib/format.ts'
import { faultMessage, library } from '../../lib/library.ts'
import type { Batch } from '../../lib/models.ts'
import { useLoad } from '../../lib/useLoad.ts'

export function Overview({ completions, open }: { completions: number; open: (id: string, rename?: boolean) => void }) {
  const { data, error, reload } = useLoad(library.batches)
  const [search, setSearch] = useState('')
  const [creating, setCreating] = useState(false)
  const [problem, setProblem] = useState('')
  const [removing, setRemoving] = useState<Batch>()
  const lastCompletions = useRef(completions)
  const filtered = data?.filter(({ name }) => name.toLowerCase().includes(search.trim().toLowerCase())) ?? []

  useEffect(() => {
    if (lastCompletions.current !== completions) {
      lastCompletions.current = completions
      void reload()
    }
  }, [completions, reload])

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

  return (
    <>
      <header className="page-header">
        <div><h1>Batches</h1><p>Keep download links together, ready for later.</p></div>
        {data && <button type="button" className="button primary" onClick={create} disabled={creating}>
          <Plus size={17} aria-hidden="true" /> New batch
        </button>}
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
        ) : (
          <div className="collection">
            <div className="batch-columns table-heading" aria-hidden="true"><span>Name</span><span>Links</span><span>Updated</span></div>
            <ul className="plain-list">
              {filtered.map((batch) => (
                <li key={batch.id} className="batch-row batch-columns">
                  <button type="button" className="row-link" onClick={() => open(batch.id)}>
                    <FolderClosed size={18} className="file-icon" aria-hidden="true" />
                    <span className="truncate" title={batch.name}>{batch.name}</span>
                  </button>
                  <span className="small muted">{counted(batch.itemCount, 'link')}<br />{batch.completedCount} completed</span>
                  <time dateTime={batch.updatedAt} className="small muted">{formatDay(batch.updatedAt)}</time>
                  <Actions label={`Actions for ${batch.name}`} items={[
                    { label: 'Rename batch', run: () => open(batch.id, true) },
                    { label: 'Delete batch', danger: true, run: () => setRemoving(batch) },
                  ]} />
                </li>
              ))}
            </ul>
          </div>
        )}
      </>}
      {removing && <Confirm title="Delete batch?" action="Delete batch" danger onClose={() => setRemoving(undefined)}
        onConfirm={async () => { await library.deleteBatch(removing.id, true); await reload() }}>
        <p>This removes <strong>{removing.name}</strong> and its {counted(removing.itemCount, 'saved link')} from Stow. It does not delete downloaded files.</p>
      </Confirm>}
    </>
  )
}
