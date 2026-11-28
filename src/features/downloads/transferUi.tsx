import { AppWindow, File, FileArchive, FileAudio, FileImage, FileText, FileVideo } from 'lucide-react'
import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { fileKind } from '../../lib/format.ts'
import type { FileKind } from '../../lib/format.ts'
import type { Job } from '../../lib/transfers.ts'

export const STOPPED = ['failed', 'canceled', 'interrupted', 'requires_browser'] as const

export const stopped = (job: Job) => (STOPPED as readonly string[]).includes(job.state)

/** Pausing a running download that cannot resume later restarts it from zero. */
export const needsPauseConfirm = (job: Job) =>
  job.state === 'downloading' && job.source === 'http' && !job.resumable

export function PauseRestart({ job, onClose, onConfirm }: {
  job: Job
  onClose: () => void
  onConfirm: () => Promise<void>
}) {
  return (
    <Confirm title="Pause this download?" action="Pause anyway" dismiss="Keep downloading"
      onClose={onClose} onConfirm={onConfirm}>
      <p>This server can&apos;t resume <strong>{job.label}</strong>. Resume will restart from the beginning.</p>
    </Confirm>
  )
}

const KIND_ICONS: Record<FileKind, typeof File> = {
  archive: FileArchive,
  video: FileVideo,
  audio: FileAudio,
  image: FileImage,
  document: FileText,
  program: AppWindow,
  other: File,
}

export function FileTile({ name }: { name: string }) {
  const kind = fileKind(name)
  const Icon = KIND_ICONS[kind]
  return <span className={`file-tile kind-${kind}`} aria-hidden="true"><Icon size={18} /></span>
}

export const SPEED_PRESETS: readonly { label: string; value: number }[] = [
  { label: '256 KiB/s', value: 256 * 1024 },
  { label: '512 KiB/s', value: 512 * 1024 },
  { label: '1 MiB/s', value: 1024 * 1024 },
  { label: '2 MiB/s', value: 2 * 1024 * 1024 },
  { label: '5 MiB/s', value: 5 * 1024 * 1024 },
  { label: '10 MiB/s', value: 10 * 1024 * 1024 },
]

export const MIN_LIMIT_KIB = 16
export const MAX_LIMIT_KIB = 1048576

export function CustomLimit({ busy, onApply }: {
  busy?: boolean
  onApply: (value: number) => void | Promise<void>
}) {
  const [text, setText] = useState('')
  const [error, setError] = useState('')
  function apply() {
    const kib = Number(text)
    if (!Number.isInteger(kib) || kib < MIN_LIMIT_KIB || kib > MAX_LIMIT_KIB) {
      setError(`Enter ${MIN_LIMIT_KIB} to ${MAX_LIMIT_KIB} KiB/s.`)
      return
    }
    setError('')
    setText('')
    void onApply(kib * 1024)
  }
  return (
    <div className="speed-custom">
      <div className="speed-custom-row">
        <input type="number" min={MIN_LIMIT_KIB} max={MAX_LIMIT_KIB} step={1} value={text}
          disabled={busy} aria-label="Custom limit in KiB/s" placeholder="KiB/s"
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter') {
              event.preventDefault()
              apply()
            }
          }} />
        <button type="button" className="button" disabled={busy || !text.trim()} onClick={apply}>Set</button>
      </div>
      {error && <p className="error small" role="alert">{error}</p>}
    </div>
  )
}
