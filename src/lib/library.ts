import { invoke } from '@tauri-apps/api/core'
import type { Batch, BatchDetail, Direction, Item, Settings } from './models.ts'

export const library = {
  batches: () => invoke<Batch[]>('list_batches'),
  createBatch: () => invoke<Batch>('create_batch'),
  renameBatch: (id: string, name: string) => invoke<Batch>('rename_batch', { id, name }),
  deleteBatch: (id: string, confirmed: boolean) => invoke<void>('delete_batch', { id, confirmed }),
  detail: (id: string) => invoke<BatchDetail>('batch_detail', { id }),
  addLink: (batchId: string, url: string, label: string, allowDuplicate: boolean) =>
    invoke<Item>('add_link', { batchId, url, label, allowDuplicate }),
  renameLink: (id: string, label: string) => invoke<Item>('rename_link', { id, label }),
  removeLink: (id: string) => invoke<void>('remove_link', { id }),
  moveLink: (id: string, direction: Direction) => invoke<void>('move_link', { id, direction }),
  originalUrl: (id: string) => invoke<string>('original_url', { id }),
  openLink: (id: string) => invoke<void>('open_link', { id }),
  settings: () => invoke<Settings>('get_settings'),
  updatePreferences: (changes: Partial<Pick<Settings, 'theme' | 'layout' | 'overviewLayout'>>) => invoke<Settings>('update_preferences', changes),
  chooseDirectory: (useDefault: boolean) => invoke<Settings>('choose_download_folder', { useDefault }),
  updateConcurrency: (value: number) => invoke<Settings>('update_concurrency', { value }),
  updateRememberSessions: (value: boolean) => invoke<Settings>('update_remember_sessions', { value }),
  updateCatchDownloads: (value: boolean) => invoke<Settings>('update_catch_downloads', { value }),
  updateStartWithWindows: (value: boolean) => invoke<Settings>('update_start_with_windows', { value }),
  updateCheckUpdates: (value: boolean) => invoke<Settings>('update_check_updates', { value }),
  nextBatchName: () => invoke<string>('next_batch_name'),
  forgetSessions: (itemId?: string) => invoke<void>('forget_sessions', { itemId: itemId ?? null }),
  chooseBatchThumbnail: (batchId: string) => invoke<boolean>('choose_batch_thumbnail', { batchId }),
  removeBatchThumbnail: (batchId: string) => invoke<void>('remove_batch_thumbnail', { batchId }),
  batchThumbnail: (batchId: string) => invoke<string | null>('batch_thumbnail', { batchId }),
}

export function faultCode(error: unknown): string | undefined {
  if (error && typeof error === 'object' && 'code' in error && typeof error.code === 'string') {
    return error.code
  }
}

export function faultMessage(error: unknown, fallback = 'Something went wrong. Please try again.'): string {
  if (faultCode(error) && error && typeof error === 'object' && 'message' in error && typeof error.message === 'string') {
    return error.message
  }
  return fallback
}
