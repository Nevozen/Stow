import { Ellipsis, Search } from 'lucide-react'
import { useId, useLayoutEffect, useRef } from 'react'
import type { ComponentProps, ReactNode } from 'react'

export function IconButton({ label, children, ...props }: ComponentProps<'button'> & { label: string }) {
  return <button type="button" className="button icon-button" aria-label={label} title={label} {...props}>{children}</button>
}

export function SearchBox({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  return (
    <label className="search-box">
      <Search size={16} aria-hidden="true" />
      <input type="search" placeholder={label} aria-label={label} value={value} onChange={(event) => onChange(event.target.value)} />
    </label>
  )
}

export function EmptyState({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
  return (
    <section className="empty">
      <div className="empty-icon" aria-hidden="true">{icon}</div>
      <h2>{title}</h2>
      {children}
    </section>
  )
}

export interface Action {
  label: string
  run: () => void
  disabled?: boolean
  danger?: boolean
}

export function Actions({ label, items }: { label: string; items: Action[] }) {
  const menu = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const id = useId()
  return (
    <>
      <IconButton ref={trigger} label={label} popoverTarget={id}><Ellipsis size={18} aria-hidden="true" /></IconButton>
      <div ref={menu} id={id} className="menu-panel" popover="auto" role="group" aria-label={label}>
        {items.map((action) => (
          <button key={action.label} type="button" disabled={action.disabled}
            className={action.danger ? 'danger-text' : undefined}
            onClick={() => {
              menu.current?.hidePopover()
              trigger.current?.focus()
              action.run()
            }}>
            {action.label}
          </button>
        ))}
      </div>
    </>
  )
}

export function Modal({ title, onClose, busy = false, children }: {
  title: string
  onClose: () => void
  busy?: boolean
  children: ReactNode
}) {
  const id = useId()
  const dialog = useRef<HTMLDialogElement>(null)
  useLayoutEffect(() => {
    const node = dialog.current!
    const previous = document.activeElement
    node.showModal()
    return () => {
      node.close()
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus()
    }
  }, [])
  return (
    <dialog ref={dialog} className="dialog" aria-labelledby={id} onCancel={(event) => {
      event.preventDefault()
      if (!busy) onClose()
    }}>
      <h2 id={id}>{title}</h2>
      {children}
    </dialog>
  )
}
