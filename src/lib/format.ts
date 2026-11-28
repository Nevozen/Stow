const day = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' })
const dateTime = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })
const number = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 })

export const formatDay = (timestamp: string) => day.format(new Date(timestamp))
export const formatDateTime = (timestamp: string) => dateTime.format(new Date(timestamp))
export const counted = (count: number, noun: string) => `${count} ${noun}${count === 1 ? '' : 's'}`

export function formatBytes(bytes: number): string {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB']
  let unit = 0
  while (bytes >= 1024 && unit < units.length - 1) {
    bytes /= 1024
    unit += 1
  }
  return `${number.format(bytes)} ${units[unit]}`
}

export const formatSpeed = (bytesPerSecond: number) => `${formatBytes(bytesPerSecond)}/s`

export function formatEta(seconds: number): string {
  const total = Math.max(0, Math.round(seconds))
  if (total < 60) return `${total} s`
  const minutes = Math.floor(total / 60)
  if (minutes < 60) return `${minutes} min`
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`
}

export type FileKind = 'archive' | 'video' | 'audio' | 'image' | 'document' | 'program' | 'other'

const KIND_EXTENSIONS: Record<Exclude<FileKind, 'other'>, string[]> = {
  archive: ['zip', 'rar', '7z', 'tar', 'gz', 'tgz', 'bz2', 'xz', 'zst', 'iso', 'cab'],
  video: ['mp4', 'mkv', 'avi', 'mov', 'wmv', 'flv', 'webm', 'm4v', 'mpg', 'mpeg', 'ts'],
  audio: ['mp3', 'wav', 'flac', 'aac', 'ogg', 'opus', 'm4a', 'wma', 'aiff'],
  image: ['jpg', 'jpeg', 'png', 'gif', 'webp', 'avif', 'bmp', 'tiff', 'svg', 'ico', 'heic', 'heif'],
  document: ['pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'rtf', 'odt', 'ods', 'odp', 'csv', 'md', 'epub'],
  program: ['exe', 'msi', 'msix', 'appx', 'appimage', 'dmg', 'deb', 'rpm', 'pkg', 'bat', 'ps1', 'cmd', 'com', 'scr'],
}

export function fileKind(name: string): FileKind {
  const extension = /\.([a-z0-9]{1,10})$/i.exec(name.trim())?.[1]?.toLowerCase() ?? ''
  for (const [kind, extensions] of Object.entries(KIND_EXTENSIONS)) {
    if (extensions.includes(extension)) return kind as FileKind
  }
  return 'other'
}

/** Script/executable extensions beyond the program kind that still ask before opening. */
const PROGRAM_EXTRA = ['vbs', 'js', 'jar', 'hta', 'lnk', 'reg']

/** Files that keep the "Only open files you trust" confirm before launching. */
export function isProgramFile(name: string): boolean {
  const extension = /\.([a-z0-9]{1,10})$/i.exec(name.trim())?.[1]?.toLowerCase() ?? ''
  return fileKind(name) === 'program' || PROGRAM_EXTRA.includes(extension)
}

/** Speed-limit gauge scale: log from 16 KiB/s (≈4%) to 100 MiB/s (100%). */
const GAUGE_MIN = 16 * 1024
const GAUGE_MAX = 100 * 1024 * 1024

/** Fraction of the semicircle gauge a byte/s value fills; null = Unlimited = full. */
export function gaugeFraction(value: number | null): number {
  if (value === null) return 1
  if (value <= 0) return 0
  if (value <= GAUGE_MIN) return 0.04
  if (value >= GAUGE_MAX) return 1
  return 0.04 + 0.96 * Math.log(value / GAUGE_MIN) / Math.log(GAUGE_MAX / GAUGE_MIN)
}
