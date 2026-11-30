import { Channel, invoke } from '@tauri-apps/api/core'

export interface UpdateInfo {
  version: string
  notes: string | null
  date: string | null
}

export interface UpdateProgress {
  downloaded: number
  total: number | null
}

export const updates = {
  check: () => invoke<UpdateInfo | null>('check_for_updates'),
  pending: () => invoke<UpdateInfo | null>('pending_update'),
  install: (onProgress: (progress: UpdateProgress) => void) => {
    const channel = new Channel<UpdateProgress>()
    channel.onmessage = onProgress
    return invoke<void>('install_update', { onProgress: channel }).finally(() => { channel.onmessage = () => undefined })
  },
}
