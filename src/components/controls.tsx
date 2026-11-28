import { Ellipsis, Search } from 'lucide-react'
import { useId, useLayoutEffect, useRef } from 'react'
import type { ComponentProps, ReactNode } from 'react'

export function IconButton({ label, className, children, ...props }: ComponentProps<'button'> & { label: string }) {
  return <button type="button" className={`button icon-button${className ? ` ${className}` : ''}`} aria-label={label} title={label} {...props}>{children}</button>
}

export function SearchBox({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  return (
    <label className="search-box">
      <Search size={16} aria-hidden="true" />
      <input type="search" placeholder={label} aria-label={label} value={value} onChange={(event) => onChange(event.target.value)} />
    </label>
  )
}

export function SegmentedControl<T extends string>({ label, options, value, onChange }: {
  label: string
  options: readonly { value: T; label: ReactNode }[]
  value: T
  onChange: (value: T) => void
}) {
  const buttons = useRef<(HTMLButtonElement | null)[]>([])
  function move(current: number, step: number) {
    const next = (current + step + options.length) % options.length
    onChange(options[next].value)
    buttons.current[next]?.focus()
  }
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map((option, index) => {
        const selected = option.value === value
        return (
          <button key={option.value} type="button" role="radio" aria-checked={selected}
            tabIndex={selected ? 0 : -1}
            ref={(node) => { buttons.current[index] = node }}
            className={selected ? 'segment selected' : 'segment'}
            onClick={() => onChange(option.value)}
            onKeyDown={(event) => {
              if (event.key === 'ArrowRight' || event.key === 'ArrowDown') {
                event.preventDefault()
                move(index, 1)
              } else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') {
                event.preventDefault()
                move(index, -1)
              }
            }}>
            {option.label}
          </button>
        )
      })}
    </div>
  )
}

export function Toggle({ label, checked, disabled, onChange }: {
  label: string
  checked: boolean
  disabled?: boolean
  onChange: (checked: boolean) => void
}) {
  return (
    <button type="button" role="switch" aria-checked={checked} aria-label={label} title={label}
      disabled={disabled} className={checked ? 'toggle on' : 'toggle'}
      onClick={() => onChange(!checked)}>
      <span className="toggle-thumb" aria-hidden="true" />
    </button>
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
