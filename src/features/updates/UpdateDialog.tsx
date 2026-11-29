import { useCallback, useEffect, useState } from 'react'
import { Modal } from '../../components/controls.tsx'
import { formatBytes } from '../../lib/format.ts'
import { faultMessage } from '../../lib/library.ts'
import { updates } from '../../lib/updates.ts'
import type { UpdateInfo, UpdateProgress } from '../../lib/updates.ts'

type Phase =
  | { kind: 'checking' }
  | { kind: 'uptodate' }
  | { kind: 'available'; update: UpdateInfo }
  | { kind: 'downloading'; update: UpdateInfo; progress: UpdateProgress }
  | { kind: 'installing' }
  | { kind: 'error'; message: string }

export function UpdateDialog({ currentVersion, initialUpdate, checkOnOpen, activeDownloads, onUpdate, onClose }: {
  currentVersion: string
  initialUpdate: UpdateInfo | null
  checkOnOpen: boolean
  activeDownloads: boolean
  onUpdate: (update: UpdateInfo | null) => void
  onClose: () => void
}) {
  const [phase, setPhase] = useState<Phase>(
    initialUpdate ? { kind: 'available', update: initialUpdate } : { kind: 'checking' },
  )

  const check = useCallback(() => updates.check().then((update) => {
    onUpdate(update)
    setPhase(update ? { kind: 'available', update } : { kind: 'uptodate' })
  }).catch((problem) => {
    setPhase({ kind: 'error', message: faultMessage(problem) })
  }), [onUpdate])

  useEffect(() => {
    if (checkOnOpen || !initialUpdate) void check()
  }, [check, checkOnOpen, initialUpdate])

  async function install(update: UpdateInfo) {
    setPhase({
      kind: 'downloading',
      update,
      progress: { downloaded: 0, total: null },
    })
    try {
      await updates.install((progress) => {
        setPhase((phase) => phase.kind === 'downloading' ? { ...phase, progress } : phase)
        if (progress.total !== null && progress.downloaded >= progress.total) setPhase({ kind: 'installing' })
      })
      setPhase({ kind: 'installing' })
    } catch (problem) {
      setPhase({ kind: 'error', message: faultMessage(problem) })
    }
  }

  const busy = phase.kind === 'downloading' || phase.kind === 'installing'
  return (
    <Modal title="Stow updates" onClose={onClose} busy={busy}>
      <div className="dialog-copy">
        {phase.kind === 'checking' && <p role="status">Checking for updates…</p>}
        {phase.kind === 'uptodate' && <p>You&apos;re up to date (Stow {currentVersion}).</p>}
        {(phase.kind === 'available' || phase.kind === 'downloading') && (
          <>
            <p><strong>Stow {phase.update.version} is available.</strong></p>
            {phase.update.notes && <p className="update-notes">{phase.update.notes}</p>}
          </>
        )}
        {phase.kind === 'available' && activeDownloads && (
          <p>Downloads in progress will stop. You can retry interrupted downloads after Stow restarts.</p>
        )}
        {phase.kind === 'downloading' && (
          <>
            <progress aria-label="Update download progress" max={phase.progress.total ?? 100}
              value={phase.progress.total ? Math.min(phase.progress.downloaded, phase.progress.total) : 0} />
            <p className="small muted" role="status">
              {phase.progress.total
                ? `${formatBytes(phase.progress.downloaded)} of ${formatBytes(phase.progress.total)} · ${Math.floor(phase.progress.downloaded * 100 / phase.progress.total)}%`
                : `${formatBytes(phase.progress.downloaded)} downloaded`}
            </p>
          </>
        )}
        {phase.kind === 'installing' && <p role="status">Installing… Stow will restart.</p>}
        {phase.kind === 'error' && <p className="error" role="alert">{phase.message}</p>}
      </div>
      <div className="dialog-actions">
        {!busy && <button type="button" className="button" onClick={onClose} autoFocus>
          {phase.kind === 'available' ? 'Not now' : 'Close'}
        </button>}
        {phase.kind === 'available' && (
          <button type="button" className="button primary" onClick={() => void install(phase.update)}>
            Update now
          </button>
        )}
        {phase.kind === 'error' && (
          <button type="button" className="button primary" onClick={() => { setPhase({ kind: 'checking' }); void check() }}>
            Try again
          </button>
        )}
      </div>
    </Modal>
  )
}
