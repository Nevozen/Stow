export type Theme = 'system' | 'light' | 'dark'
export type Layout = 'list' | 'grid'
export type Direction = 'up' | 'down'

export interface Settings {
  theme: Theme
  layout: Layout
  downloadDirectory: string | null
  concurrency: number
  speedLimit: number | null
  connections: number
  rememberSessions: boolean
  overviewLayout: Layout
  catchDownloads: boolean
  startWithWindows: boolean
  checkUpdates: boolean
}

export interface Batch {
  id: string
  name: string
  updatedAt: string
  itemCount: number
  completedCount: number
  thumbnail: string | null
}

export interface Item {
  id: string
  displayLabel: string
  host: string
  knownSizeBytes: number | null
  hasSession: boolean
}

export interface BatchDetail {
  batch: Batch
  items: Item[]
}
