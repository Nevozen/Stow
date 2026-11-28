import { Check } from 'lucide-react'
import { useLayoutEffect, useRef, useState } from 'react'
import type { KeyboardEvent as ReactKeyboardEvent, MouseEvent as ReactMouseEvent, RefObject } from 'react'

export interface MenuAction {
  label: string
  run?: () => void
  disabled?: boolean
  danger?: boolean
  checked?: boolean
}

export interface MenuState {
  x: number
  y: number
  items: MenuAction[]
  label: string
}

/** Right-click / Shift+F10 / ⋯-button context menu: cursor-positioned, viewport-clamped,
    fully keyboard navigable, restores focus to the invoking element on close. */
export function ContextMenu({ x, y, items, label, onClose }: MenuState & { onClose: () => void }) {
  const menu = useRef<HTMLDivElement>(null)
  const [position, setPosition] = useState({ left: x, top: y })
  const closeRef = useRef(onClose)
  closeRef.current = onClose

  useLayoutEffect(() => {
    const restore = document.activeElement
    const node = menu.current!
    const rect = node.getBoundingClientRect()
    const margin = 8
    setPosition({
      left: Math.max(margin, Math.min(x, window.innerWidth - rect.width - margin)),
      top: Math.max(margin, Math.min(y, window.innerHeight - rect.height - margin)),
    })
    enabledItems(node)[0]?.focus()
    const outside = (event: PointerEvent) => {
      if (!node.contains(event.target as Node)) closeRef.current()
    }
    document.addEventListener('pointerdown', outside, true)
    return () => {
      document.removeEventListener('pointerdown', outside, true)
      if (restore instanceof HTMLElement && restore.isConnected) restore.focus()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  function enabledItems(node: HTMLElement): HTMLElement[] {
    return [...node.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled), [role="menuitemradio"]:not(:disabled)')]
  }

  function move(step: number) {
    const items = enabledItems(menu.current!)
    const current = items.indexOf(document.activeElement as HTMLElement)
    const next = current < 0 ? (step > 0 ? 0 : items.length - 1) : (current + step + items.length) % items.length
    items[next]?.focus()
  }

  function activate(item: MenuAction) {
    if (item.disabled) return
    closeRef.current()
    item.run?.()
  }

  return (
    <div ref={menu} className="menu-panel context-menu" role="menu" aria-label={label}
      style={{ position: 'fixed', left: position.left, top: position.top }}
      onContextMenu={(event) => event.preventDefault()}
      onKeyDown={(event) => {
        if (event.key === 'ArrowDown') { event.preventDefault(); move(1) }
        else if (event.key === 'ArrowUp') { event.preventDefault(); move(-1) }
        else if (event.key === 'Home') { event.preventDefault(); enabledItems(menu.current!)[0]?.focus() }
        else if (event.key === 'End') { event.preventDefault(); enabledItems(menu.current!).at(-1)?.focus() }
        else if (event.key === 'Escape' || event.key === 'Tab') { event.preventDefault(); closeRef.current() }
      }}>
      {items.map((item) => (
        <button key={item.label} type="button"
          role={item.checked === undefined ? 'menuitem' : 'menuitemradio'}
          aria-checked={item.checked === undefined ? undefined : item.checked}
          disabled={item.disabled}
          className={item.danger ? 'danger-text' : undefined}
          onClick={() => activate(item)}>
          {item.checked === undefined ? item.label : (
            <span className="menu-check">
              {item.checked ? <Check size={14} aria-hidden="true" /> : <span className="menu-check-blank" aria-hidden="true" />}
              {item.label}
            </span>
          )}
        </button>
      ))}
    </div>
  )
}

/** Row-level helper: opens the menu at the pointer, or at the row's edge for keyboard invocation. */
export function openMenu(
  setMenu: (state: MenuState | undefined) => void,
  event: ReactMouseEvent,
  items: () => MenuAction[],
  label: string,
) {
  event.preventDefault()
  const point = event.type === 'contextmenu' && event.clientX !== 0
    ? { x: event.clientX, y: event.clientY }
    : (() => {
        const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
        return { x: rect.left + 16, y: rect.top + rect.height / 2 }
      })()
  setMenu({ ...point, items: items(), label })
}

/** Returns handlers for a row's context-menu triggers (right-click, Shift+F10, ContextMenu key). */
export function rowMenuProps(
  setMenu: (state: MenuState | undefined) => void,
  items: () => MenuAction[],
  label: string,
  rowRef?: RefObject<HTMLElement | null>,
) {
  return {
    onContextMenu: (event: ReactMouseEvent) => openMenu(setMenu, event, items, label),
    onKeyDown: (event: ReactKeyboardEvent) => {
      if ((event.key === 'F10' && event.shiftKey) || event.key === 'ContextMenu') {
        event.preventDefault()
        const rect = (rowRef?.current ?? (event.currentTarget as HTMLElement)).getBoundingClientRect()
        setMenu({ x: rect.left + 16, y: rect.top + rect.height / 2, items: items(), label })
      }
    },
  }
}
