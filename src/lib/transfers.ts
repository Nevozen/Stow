import { invoke } from '@tauri-apps/api/core'
import type { Settings } from './models.ts'

export type JobState = 'queued' | 'downloading' | 'paused' | 'completed' | 'failed' | 'canceled' | 'interrupted' | 'requires_browser'
export type Intent = 'start' | 'retry' | 'redownload'
export type Priority = 'low' | 'normal' | 'high'

export interface Job {
  id: string
  itemId: string | null
  label: string
  host: string
  state: JobState
  source: 'http' | 'browser'
  priority: Priority
  filename: string | null
  downloadedBytes: number
  totalBytes: number | null
  message: string | null
  createdAt: string
  finishedAt: string | null
  canPause: boolean
  canResume: boolean
  resumable: boolean
  speedBytes: number | null
  missing: boolean
  /** Set while a running transfer winds down after Pause or Cancel. */
  stopping: 'pausing' | 'canceling' | null
  /** Set while a dropped connection waits to reconnect. */
  retry: { attempt: number; limit: number; inSeconds: number } | null
}

/** A failed or interrupted job that kept its downloaded part for Resume. */
export const keepsPart = (job: Job) => (job.state === 'failed' || job.state === 'interrupted') && job.canResume

export interface Preview {
  ids: string[]
  knownBytes: number
  unknownCount: number
  skipped: number
}

interface Enqueued {
  started: number
  skipped: number
  jobId: string | null
}

export interface BrowserPrompt {
  id: string
  kind: 'handoff' | 'catch'
  label: string
  host: string
  filename: string
  totalBytes: number | null
  finished: boolean
}

/** A browser download Stow accepted that has no job yet while Stow opens it. */
export interface StartingDownload {
  id: string
  name: string
  host: string
  totalBytes: number | null
}

export type BrowserBatchTarget = { kind: 'new'; name: string | null } | { kind: 'existing'; id: string }

export const transfers = {
  jobs: () => invoke<Job[]>('list_jobs'),
  start: (itemId: string, intent: Intent, priority?: Priority) =>
    invoke<Enqueued>('start_item', { itemId, intent, priority: priority ?? null }),
  preview: (batchId: string, ids: string[] | null) => invoke<Preview>('preview_batch', { batchId, ids }),
  startBatch: (batchId: string, ids: string[], priority?: Priority, directory?: string | null) =>
    invoke<Enqueued>('start_batch', { batchId, ids, priority: priority ?? null, directory: directory ?? null }),
  pause: (id: string) => invoke<void>('pause_job', { id }),
  resume: (id: string) => invoke<void>('resume_job', { id }),
  pauseAll: () => invoke<number>('pause_all'),
  resumeAll: () => invoke<number>('resume_all'),
  remove: (ids: string[], deleteFiles = false) => invoke<number>('remove_jobs', { ids, deleteFiles }),
  setPriority: (id: string, priority: Priority) => invoke<void>('set_job_priority', { id, priority }),
  rename: (id: string, name: string) => invoke<string>('rename_job', { id, name }),
  moveFile: (id: string) => invoke<boolean>('move_job_file', { id }),
  cancel: (id: string) => invoke<void>('cancel_job', { id }),
  openFolder: () => invoke<void>('open_download_folder'),
  /** The folder downloads go to unless a prompt picks another. */
  saveFolder: () => invoke<string>('save_folder'),
  /** Pick a folder for one prompt's downloads; null when the picker is closed. */
  chooseSaveFolder: (current: string | null) => invoke<string | null>('choose_save_folder', { current }),
  updateSpeedLimit: (value: number | null) => invoke<Settings>('update_speed_limit', { value }),
  updateConnections: (value: number) => invoke<Settings>('update_connections', { value }),
  stopAndExit: () => invoke<void>('stop_and_exit'),
  openFile: (id: string) => invoke<void>('open_downloaded_file', { id }),
  reveal: (id: string) => invoke<void>('reveal_downloaded_file', { id }),
  continueInBrowser: (itemId: string) => invoke<void>('continue_browser_download', { itemId }),
  browserPrompts: () => invoke<BrowserPrompt[]>('browser_prompts'),
  decideBrowser: (id: string, accept: boolean, filename?: string, priority?: Priority, batch?: BrowserBatchTarget, directory?: string | null) =>
    invoke<string | null>('decide_browser_download', {
      id, accept, filename: filename ?? null, priority: priority ?? null, directory: directory ?? null, batch: batch ?? null,
    }),
}

export const stateLabel: Record<JobState, string> = {
  queued: 'Queued', downloading: 'Downloading', paused: 'Paused', completed: 'Completed',
  failed: 'Failed', canceled: 'Canceled', interrupted: 'Interrupted', requires_browser: 'Requires browser',
}

export const nonterminal = (job: Job) => job.state === 'queued' || job.state === 'downloading' || job.state === 'paused'

export function itemJobs(jobs: Job[]) {
  const latest = new Map<string, Job>()
  const completed = new Set<string>()
  for (const job of jobs) {
    if (!job.itemId) continue
    if (!latest.has(job.itemId)) latest.set(job.itemId, job)
    if (job.state === 'completed') completed.add(job.itemId)
  }
  return { latest, completed }
}
