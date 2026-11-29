import { invoke } from '@tauri-apps/api/core'

export type BrowserKind = 'chrome' | 'edge' | 'brave'

export interface SetupBrowser {
  kind: BrowserKind
  name: string
  installed: boolean
  /** Stow is registered as this browser's native messaging host. */
  connected: boolean
  extensionsUrl: string
}

export interface SetupStatus {
  browsers: SetupBrowser[]
  extensionFolder: string | null
  /** The companion extension has talked to this Stow session. */
  extensionSeen: boolean
}

/** Set once the companion has been seen, so Settings can say so after a restart. */
export const EXTENSION_SEEN_KEY = 'stow:handoff-extension-seen'
/** Set once the first-run recommendation has been answered. */
export const OFFER_KEY = 'stow:handoff-offer'

export const handoff = {
  status: () => invoke<SetupStatus>('browser_setup_status'),
  connect: () => invoke<SetupStatus>('connect_browsers'),
  openBrowser: (kind: BrowserKind) => invoke<void>('open_browser_for_setup', { kind }),
  revealFolder: () => invoke<void>('reveal_extension_folder'),
}

export function browserNames(browsers: SetupBrowser[]): string {
  const names = browsers.map(({ name }) => name)
  return names.length <= 1 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`
}
