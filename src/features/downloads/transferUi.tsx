import { AppWindow, File, FileArchive, FileAudio, FileImage, FileText, FileVideo } from 'lucide-react'
import { useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { fileKind, formatSpeed } from '../../lib/format.ts'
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

/** Live area chart of the aggregate download speed ring buffer (up to 60 s). */
export function SpeedChart({ samples, label }: { samples: readonly number[]; label: string }) {
  const peak = Math.max(...samples, 1)
  const y = (value: number) => 40 - (value / peak) * 30
  const points = samples.length < 2
    ? `0,${y(samples[0] ?? 0)} 100,${y(samples[0] ?? 0)}`
    : samples.map((value, index) => `${(index / (samples.length - 1)) * 100},${y(value)}`).join(' ')
  return (
    <svg className="speed-chart" viewBox="0 0 100 40" preserveAspectRatio="none" role="img" aria-label={label}>
      <polyline className="chart-area" points={`0,40 ${points} 100,40`} />
      <polyline className="chart-line" points={points} />
    </svg>
  )
}

/** Semicircle gauge of current speed against the configured limit. */
export function SpeedGauge({ speed, limit }: { speed: number; limit: number | null }) {
  const point = (fraction: number): [number, number] => {
    const angle = Math.PI * (1 - fraction)
    return [60 + 48 * Math.cos(angle), 58 - 48 * Math.sin(angle)]
  }
  const arc = (from: number, to: number) => {
    const [x0, y0] = point(from)
    const [x1, y1] = point(to)
    return `M ${x0} ${y0} A 48 48 0 0 1 ${x1} ${y1}`
  }
  const fraction = limit === null || limit === 0 ? 0 : Math.min(speed / limit, 1)
  const level = fraction >= 0.85 ? 'high' : fraction >= 0.6 ? 'mid' : 'low'
  const summary = limit === null
    ? 'No download speed limit'
    : `Downloading at ${formatSpeed(speed)} of the ${formatSpeed(limit)} limit`
  return (
    <>
      <svg className="gauge" viewBox="0 0 120 64" role="img" aria-label={summary}>
        <path className="gauge-segment" style={{ stroke: 'var(--success)' }} d={arc(0, 0.6)} />
        <path className="gauge-segment" style={{ stroke: 'var(--warning)' }} d={arc(0.6, 0.85)} />
        <path className="gauge-segment" style={{ stroke: 'var(--primary)' }} d={arc(0.85, 1)} />
        {limit !== null && fraction > 0 && (
          <path className={`gauge-progress ${level}`} d={arc(0, Math.max(fraction, 0.02))} />
        )}
      </svg>
      <p className="gauge-legend">{limit === null ? 'Unlimited' : `${formatSpeed(speed)} of ${formatSpeed(limit)}`}</p>
    </>
  )
}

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
