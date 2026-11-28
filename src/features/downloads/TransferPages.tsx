import type { Settings } from '../../lib/models.ts'
import type { Job } from '../../lib/transfers.ts'
import { CompletedPage } from './CompletedPage.tsx'
import { DownloadsPage } from './DownloadsPage.tsx'

export function TransferPages({ completedPage, jobs, error, refresh, settings, onSpeedLimit }: {
  completedPage: boolean
  jobs: Job[] | null
  error: string
  refresh: () => Promise<void>
  settings: Settings
  onSpeedLimit: (value: number | null) => Promise<void>
}) {
  if (completedPage) return <CompletedPage jobs={jobs} error={error} refresh={refresh} />
  return <DownloadsPage jobs={jobs} error={error} refresh={refresh} settings={settings} onSpeedLimit={onSpeedLimit} />
}
