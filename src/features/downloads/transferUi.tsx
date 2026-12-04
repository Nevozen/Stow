import { AppWindow, File, FileArchive, FileAudio, FileImage, FileText, FileVideo, FolderOpen } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Confirm } from '../../components/Confirm.tsx'
import { Modal } from '../../components/controls.tsx'
import { faultMessage } from '../../lib/library.ts'
import { fileKind, formatSpeed, gaugeFraction } from '../../lib/format.ts'
import { transfers } from '../../lib/transfers.ts'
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

/**
 * Where a download prompt saves its files: the download folder from Settings
 * until the user picks another folder for this prompt.
 */
export function SaveTo({ folder, onChange, disabled = false }: {
  folder: string | null
  onChange: (folder: string) => void
  disabled?: boolean
}) {
  const [standard, setStandard] = useState<string>()
  const [error, setError] = useState('')
  useEffect(() => {
    let live = true
    transfers.saveFolder().then((path) => { if (live) setStandard(path) }).catch(() => undefined)
    return () => { live = false }
  }, [])
  const shown = folder ?? standard
  async function choose() {
    setError('')
    try {
      const picked = await transfers.chooseSaveFolder(shown ?? null)
      if (picked) onChange(picked)
    } catch (problem) {
      setError(faultMessage(problem))
    }
  }
  return <div className="save-to">
    <span className="save-to-label">Save to</span>
    <div className="save-to-row">
      <FolderOpen size={15} aria-hidden="true" />
      <span className="save-to-path" title={shown} aria-label="Save to folder">{shown ?? 'Download folder'}</span>
      <button type="button" className="button" disabled={disabled} onClick={() => void choose()}>Change…</button>
    </div>
    {error && <p className="error small" role="alert">{error}</p>}
  </div>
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

const GAUGE_SEGMENTS: readonly { from: number; to: number; tone: string }[] = [
  { from: 0, to: 0.6, tone: 'var(--success)' },
  { from: 0.6, to: 0.85, tone: 'var(--warning)' },
  { from: 0.85, to: 1, tone: 'var(--primary)' },
]

const GAUGE_CENTER = { x: 60, y: 58 }
const GAUGE_RADIUS = 48
const GAUGE_STROKE = 10
/** Butt-capped segments overlap by this fraction so no anti-aliasing seam shows between them. */
const SEAM = 0.004
const INNER_RADIUS = 34

function gaugePoint(fraction: number, radius: number): [number, number] {
  const angle = Math.PI * (1 - fraction)
  return [GAUGE_CENTER.x + radius * Math.cos(angle), GAUGE_CENTER.y - radius * Math.sin(angle)]
}

function gaugeArc(from: number, to: number, radius: number): string {
  const [x0, y0] = gaugePoint(from, radius)
  const [x1, y1] = gaugePoint(to, radius)
  return `M ${x0} ${y0} A ${radius} ${radius} 0 0 1 ${x1} ${y1}`
}

function easeOutBack(t: number): number {
  const c1 = 1.70158
  const c3 = c1 + 1
  return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2)
}

function useReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() => matchMedia('(prefers-reduced-motion: reduce)').matches)
  useEffect(() => {
    const query = matchMedia('(prefers-reduced-motion: reduce)')
    const update = () => setReduced(query.matches)
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update)
  }, [])
  return reduced
}

/** Tweens a number toward `target` with a soft-overshoot ease; instant under reduced motion. */
function useTween(target: number, duration = 700): number {
  const reduced = useReducedMotion()
  const [value, setValue] = useState(0)
  const live = useRef(0)
  useEffect(() => {
    if (reduced) {
      live.current = target
      return
    }
    const from = live.current
    const started = performance.now()
    let frame = 0
    const tick = (now: number) => {
      const t = Math.min(1, (now - started) / duration)
      const next = from + (target - from) * easeOutBack(t)
      live.current = next
      setValue(next)
      if (t < 1) frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(frame)
  }, [target, duration, reduced])
  return reduced ? target : value
}

/** Semicircle gauge of the configured speed limit on a log scale; a thin inner arc tracks live speed. */
export function SpeedGauge({ speed, limit }: { speed: number; limit: number | null }) {
  const target = gaugeFraction(limit)
  const fill = useTween(target)
  const live = useTween(gaugeFraction(speed), 400)
  const shown = useTween(limit ?? 0)
  const summary = limit === null
    ? `Speed limit unlimited, current ${formatSpeed(speed)}`
    : `Speed limit ${formatSpeed(limit)}, current ${formatSpeed(speed)}`
  const shownFill = Math.min(1, Math.max(0, fill))
  const [needleX, needleY] = gaugePoint(shownFill, GAUGE_RADIUS - 10)
  const tone = (fraction: number) => GAUGE_SEGMENTS.find(({ to }) => fraction <= to)?.tone ?? 'var(--primary)'
  const cap = (fraction: number, color: string) => {
    const [cx, cy] = gaugePoint(fraction, GAUGE_RADIUS)
    return <circle cx={cx} cy={cy} r={GAUGE_STROKE / 2} style={{ fill: color }} />
  }
  return (
    <div className="gauge-wrap" data-fraction={target.toFixed(2)} role="img" aria-label={summary}>
      <svg className="gauge" viewBox="0 0 120 64" aria-hidden="true">
        <g className="gauge-track">
          {GAUGE_SEGMENTS.map((segment) => (
            <path key={segment.from} style={{ stroke: segment.tone }}
              d={gaugeArc(segment.from, Math.min(1, segment.to + SEAM), GAUGE_RADIUS)} />
          ))}
          {cap(0, tone(0))}
          {cap(1, tone(1))}
        </g>
        {shownFill > 0 && (
          <g className="gauge-fill">
            {GAUGE_SEGMENTS.filter((segment) => shownFill > segment.from).map((segment) => (
              <path key={segment.from} style={{ stroke: segment.tone }}
                d={gaugeArc(segment.from, Math.min(shownFill, segment.to + SEAM), GAUGE_RADIUS)} />
            ))}
            {cap(0, tone(0))}
            {cap(shownFill, tone(shownFill))}
          </g>
        )}
        {live > 0 && (
          <path className="gauge-live" pathLength={1} strokeDasharray={`${Math.min(live, 1)} 1`}
            d={gaugeArc(0, 1, INNER_RADIUS)} />
        )}
        <line className="gauge-needle" x1={GAUGE_CENTER.x} y1={GAUGE_CENTER.y} x2={needleX} y2={needleY} />
        <circle className="gauge-hub" cx={GAUGE_CENTER.x} cy={GAUGE_CENTER.y} r={3} />
      </svg>
      <p className="gauge-legend">{limit === null ? 'Unlimited' : formatSpeed(Math.max(Math.round(shown), 0))}</p>
    </div>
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

/** Rename dialog shared by the downloads and completed pages; selects the stem, keeps the extension. */
export function RenameFile({ job, onClose, onSaved }: {
  job: Job
  onClose: () => void
  onSaved?: (name: string) => void
}) {
  const [name, setName] = useState(job.filename ?? job.label)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  async function submit() {
    setBusy(true)
    setError('')
    try {
      const final = await transfers.rename(job.id, name)
      onSaved?.(final)
      onClose()
    } catch (problem) {
      setError(faultMessage(problem))
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal title="Rename file" onClose={onClose} busy={busy}>
      <form className="dialog-form" onSubmit={(event) => { event.preventDefault(); void submit() }}>
        <label>File name
          <input aria-label="File name" value={name} autoFocus required
            onChange={(event) => setName(event.target.value)}
            onFocus={(event) => {
              const dot = event.currentTarget.value.lastIndexOf('.')
              event.currentTarget.setSelectionRange(0, dot > 0 ? dot : event.currentTarget.value.length)
            }} />
        </label>
        {error && <p className="error" role="alert">{error}</p>}
        <div className="dialog-actions">
          <button type="button" className="button" onClick={onClose} disabled={busy}>Cancel</button>
          <button type="submit" className="button primary" disabled={busy || !name.trim()}>Rename</button>
        </div>
      </form>
    </Modal>
  )
}
