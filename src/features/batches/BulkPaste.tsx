import { invoke } from '@tauri-apps/api/core'
import { useState } from 'react'
import { Modal } from '../../components/controls.tsx'
import { counted } from '../../lib/format.ts'
import { faultMessage } from '../../lib/library.ts'
import { changeSelection } from '../../lib/selection.ts'

interface ReviewLine {
  line: number
  label: string | null
  host: string | null
  issue: 'invalid' | 'duplicate' | null
}

export function BulkPaste({ batchId, onClose, onSaved }: {
  batchId: string
  onClose: () => void
  onSaved: (added: number, skipped: number) => Promise<void>
}) {
  const [text, setText] = useState('')
  const [review, setReview] = useState<ReviewLine[] | null>(null)
  const [selected, setSelected] = useState(new Set<string>())
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  async function submit() {
    setBusy(true)
    setError('')
    try {
      if (!review) {
        const entries = await invoke<ReviewLine[]>('preview_paste', { batchId, input: text })
        setReview(entries)
        setSelected(new Set(entries.filter((line) => !line.issue).map((line) => String(line.line))))
      } else {
        const lines = text.split(/\r?\n/)
        const urls = review.filter((entry) => selected.has(String(entry.line))).map((entry) => lines[entry.line - 1])
        const saved = await invoke<{ added: number; skipped: number }>('save_paste', { batchId, urls })
        await onSaved(saved.added, saved.skipped)
        onClose()
      }
    } catch (problem) {
      setError(faultMessage(problem))
    } finally {
      setBusy(false)
    }
  }

  return <Modal title="Paste multiple links" onClose={onClose} busy={busy}>
    <form className="dialog-form" onSubmit={(event) => { event.preventDefault(); void submit() }}>
      {!review ? <label>One URL per line
        <textarea value={text} rows={7} spellCheck={false} autoFocus onChange={(event) => setText(event.target.value)} />
      </label> : <>
        <p className="muted small">Check the links to save. Invalid and duplicate lines are skipped.</p>
        <div className="bulk-lines" role="group" aria-label="Link preview">
          {review.length === 0 && <p className="muted small">There are no links to add.</p>}
          {review.map(({ line, issue, label, host }) => <label key={line}>
            <input type="checkbox" disabled={busy || issue !== null} checked={selected.has(String(line))}
              onChange={(event) => setSelected(changeSelection(selected, [String(line)], event.target.checked))} />
            <span className="truncate" title={label ?? undefined}>
              {line}. {label ?? 'Invalid URL'} {host && <small className="muted">&middot; {host}</small>}
              {issue === 'duplicate' && <small className="warning-text"> &middot; Duplicate</small>}
            </span>
          </label>)}
        </div>
      </>}
      <p className="muted small">No transfers start from bulk paste.</p>
      {error && <p className="error" role="alert">{error}</p>}
      <div className="dialog-actions">
        <button className="button" type="button" onClick={onClose} disabled={busy}>Cancel</button>
        {review && <button className="button" type="button" onClick={() => setReview(null)} disabled={busy}>Edit links</button>}
        <button className="button primary" type="submit" disabled={busy || (review ? selected.size === 0 : !text.trim())}>
          {review ? `Add ${counted(selected.size, 'link')}` : 'Review links'}
        </button>
      </div>
    </form>
  </Modal>
}
