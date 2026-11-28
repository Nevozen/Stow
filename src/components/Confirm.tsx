import { useState } from 'react'
import type { ReactNode } from 'react'
import { faultMessage } from '../lib/library.ts'
import { Modal } from './controls.tsx'

export function Confirm({ title, action, dismiss = 'Cancel', danger = false, children, onClose, onConfirm }: {
  title: string
  action: string
  dismiss?: string
  danger?: boolean
  children: ReactNode
  onClose: () => void
  onConfirm: () => Promise<void>
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  return (
    <Modal title={title} onClose={onClose} busy={busy}>
      <div className="dialog-copy">{children}</div>
      {error && <p className="error" role="alert">{error}</p>}
      <div className="dialog-actions">
        <button type="button" className="button" onClick={onClose} disabled={busy} autoFocus>{dismiss}</button>
        <button type="button" className={`button ${danger ? 'danger' : 'primary'}`} disabled={busy} onClick={async () => {
          setBusy(true)
          setError('')
          try {
            await onConfirm()
            onClose()
          } catch (problem) {
            setError(faultMessage(problem))
          } finally {
            setBusy(false)
          }
        }}>{action}</button>
      </div>
    </Modal>
  )
}
