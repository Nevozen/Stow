import type { Job } from './transfers.ts'

export type SortKey = 'added' | 'name' | 'size' | 'progress' | 'speed' | 'priority'
export type SortDirection = 'asc' | 'desc'

export interface SortChoice {
  key: SortKey
  direction: SortDirection
}

export const SORT_KEYS: readonly { value: SortKey; label: string }[] = [
  { value: 'added', label: 'Date added' },
  { value: 'name', label: 'Name' },
  { value: 'size', label: 'Size' },
  { value: 'progress', label: 'Progress' },
  { value: 'speed', label: 'Speed' },
  { value: 'priority', label: 'Priority' },
]

const PRIORITY_RANK: Record<Job['priority'], number> = { low: 0, normal: 1, high: 2 }

/** Compare two jobs by the chosen key in ascending order. */
export function compareJobs(a: Job, b: Job, key: SortKey): number {
  switch (key) {
    case 'name':
      return (a.filename ?? a.label).localeCompare(b.filename ?? b.label)
    case 'size':
      return (a.totalBytes ?? -1) - (b.totalBytes ?? -1)
    case 'progress': {
      const progress = (job: Job) =>
        job.totalBytes !== null && job.totalBytes > 0 ? job.downloadedBytes / job.totalBytes : 0
      return progress(a) - progress(b)
    }
    case 'speed':
      return (a.speedBytes ?? 0) - (b.speedBytes ?? 0)
    case 'priority':
      return PRIORITY_RANK[a.priority] - PRIORITY_RANK[b.priority]
    case 'added':
    default:
      return a.createdAt.localeCompare(b.createdAt)
  }
}

export function sortJobs(jobs: Job[], choice: SortChoice): Job[] {
  const direction = choice.direction === 'desc' ? -1 : 1
  return [...jobs].sort((a, b) => direction * compareJobs(a, b, choice.key))
}
