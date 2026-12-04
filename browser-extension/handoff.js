const HOST = 'com.nevozen.stow'
const CONTROLS = 2
const int = (value) => Number.isSafeInteger(value) && value >= 0
const delay = (ms) => new Promise((resolve) => globalThis.setTimeout(resolve, ms))
// Each download the companion asks about starts Stow's native messaging host,
// so it asks about a few at a time, like Stow's own limit on open offers.
const MAX_FOLLOWING = 8
const FRESH_MS = 60_000

// Downloads the companion is asking Stow about. The browser opens its Save As
// dialog only after every extension finishes the file name step, so holding
// that step keeps the dialog closed until the user chooses in Stow.
const following = new Map()

/** For downloads.onDeterminingFilename: true when the file name step is held. */
export function holdFilename(download, suggest) {
  const entry = following.get(download?.id)
  if (!entry) return false
  entry.suggest = suggest
  entry.filename = download.filename
  entry.named?.()
  return true
}

/**
 * For downloads.onCreated: true for a download that is starting now.
 *
 * Browsers fire onCreated again for every download in their history each time
 * they start. Asking Stow about each one would start its native host once per
 * entry, which can bog down the whole computer, so finished, interrupted, and
 * older downloads are left alone.
 */
export function isNewDownload(download, now = Date.now()) {
  if (!download || download.incognito || download.byExtensionId || download.state !== 'in_progress') return false
  const started = Date.parse(download.startTime)
  return Number.isFinite(started) && Math.abs(now - started) < FRESH_MS
}

function release(id) {
  const entry = following.get(id)
  following.delete(id)
  try {
    entry?.suggest?.()
  } catch {
    // The download may already be gone.
  }
}

function baseName(path) {
  return path?.split(/[\\/]/).pop() || ''
}

function httpUrl(value) {
  try {
    const url = new URL(value)
    if (['http:', 'https:'].includes(url.protocol) && !url.username && !url.password) return url.href
  } catch {
    // Some downloads have an empty or non-web URL.
  }
  return undefined
}

function origin(value) {
  const url = httpUrl(value)
  return url ? new URL(url).origin : undefined
}

function status(item) {
  const received = int(item?.bytesReceived) ? item.bytesReceived : 0
  return { received, total: int(item?.totalBytes) && item.totalBytes >= received ? item.totalBytes : null }
}

function channel(api) {
  const port = api.runtime.connectNative(HOST)
  let resolveReply
  let open = true
  port.onMessage.addListener((reply) => resolveReply?.(reply))
  port.onDisconnect.addListener(() => {
    // Read lastError so Chrome does not log an unchecked error on a missing host.
    void api.runtime.lastError
    open = false
    resolveReply?.('leave')
  })
  return {
    async ask(message) {
      if (!open) return 'leave'
      let timer
      try {
        return await new Promise((resolve) => {
          resolveReply = resolve
          timer = globalThis.setTimeout(() => resolve('leave'), 4000)
          port.postMessage(message)
        })
      } finally {
        globalThis.clearTimeout(timer)
        resolveReply = undefined
      }
    },
    close() { if (open) port.disconnect() },
  }
}

export async function connectionStatus(api) {
  let connection
  try {
    connection = channel(api)
    const status = await connection.ask({ type: 'status' })
    if (['ready', 'watching', 'busy', 'catching'].includes(status)) return status
  } catch {
    // A host that is missing or cannot be started leaves the browser in charge.
  } finally {
    connection?.close()
  }
  return 'unavailable'
}

async function cookiesFor(api, url) {
  try {
    const all = await api.cookies.getAll({ url })
    return all.map((entry) => `${entry.name}=${entry.value}`).join('; ')
  } catch {
    // No cookies permission or an unavailable store still allows the takeover;
    // the host falls back to tracking the browser download if it needs them.
    return ''
  }
}

export async function follow(api, id, wait = delay) {
  if (following.has(id) || following.size >= MAX_FOLLOWING) return
  const { downloads } = api
  const item = async () => (await downloads.search({ id }))[0]
  let connection
  let pausedForStow = false
  const entry = {}
  following.set(id, entry)
  try {
    connection = channel(api)
    if (await connection.ask({ type: 'probe' }) !== 'match') return
    const initial = await item()
    const fileOrigin = origin(initial?.finalUrl || initial?.url)
    if (!fileOrigin || initial.incognito || initial.state === 'interrupted'
        || !['safe', 'accepted', 'deepScannedSafe', 'allowlistedByPolicy'].includes(initial.danger)
        || ['text/html', 'application/xhtml+xml'].includes(initial.mime)) return
    const origins = [...new Set([fileOrigin, origin(initial.url), origin(initial.referrer)].filter(Boolean))]
    if (await connection.ask({ type: 'claim', origins }) !== 'hold') return

    if (initial.state === 'in_progress' && !initial.paused) {
      try {
        await downloads.pause(id)
        pausedForStow = true
      } catch {
        // A small download can already have finished. Re-read the browser's state.
      }
    }
    const current = await item()
    if (!current || current.state === 'interrupted' || (current.state === 'in_progress' && !current.paused)) return
    // While its file name step is held the browser may not know the name yet.
    if (!current.filename && entry.filename === undefined) {
      await Promise.race([new Promise((resolve) => { entry.named = resolve }), wait(1500)])
    }
    let action = await connection.ask({
      type: 'offer',
      controls: CONTROLS,
      origin: fileOrigin,
      filename: baseName(current.filename) || baseName(entry.filename),
      finished: current.state === 'complete',
      ...status(current),
    })
    while (action === 'wait') {
      await wait(400)
      action = await connection.ask({ type: 'poll' })
    }

    if (action === 'send') {
      const url = current.finalUrl || current.url
      action = await connection.ask({
        type: 'transfer',
        url,
        ...(httpUrl(current.url) ? { original: current.url } : {}),
        referrer: origin(current.referrer) ?? null,
        userAgent: navigator.userAgent,
        cookie: await cookiesFor(api, url),
      })
      while (action === 'wait') {
        await wait(400)
        action = await connection.ask({ type: 'poll' })
      }
    }

    if (action === 'release') {
      // Stow adopted the download: erase the browser's held copy for good.
      pausedForStow = false
      await downloads.cancel(id).catch(() => {})
      await downloads.erase({ id }).catch(() => {})
      return
    }

    let cancelSent = false
    let pausedByStow = false
    // The browser keeps this download, so let it finish choosing where to save.
    if (action === 'run' || action === 'pause') release(id)
    while (action === 'run' || action === 'cancel' || action === 'pause') {
      if (action === 'cancel' && !cancelSent) {
        pausedForStow = false
        cancelSent = true
        await downloads.cancel(id)
        release(id)
      } else if (action === 'run' && pausedForStow) {
        pausedForStow = false
        await downloads.resume(id).catch(() => {})
      } else if (action === 'pause') {
        const held = await item()
        if (held?.state === 'in_progress' && !held.paused) {
          await downloads.pause(id).then(() => { pausedByStow = true }).catch(() => {})
        }
      } else if (action === 'run' && pausedByStow) {
        const held = await item()
        if (held?.paused) {
          pausedByStow = false
          await downloads.resume(id).catch(() => {})
        }
      }
      const latest = await item()
      const outcome = latest?.state ?? 'interrupted'
      action = await connection.ask({
        type: 'update',
        ...status(latest),
        paused: Boolean(latest?.paused),
        outcome,
        ...(outcome === 'complete' ? {
          path: latest.filename,
          size: int(latest.fileSize) ? latest.fileSize : null,
        } : {}),
      })
      if (outcome !== 'in_progress') break
      await wait(400)
    }
  } catch {
    // Leave the browser's normal download UI and safety checks in charge.
  } finally {
    if (pausedForStow) await downloads.resume(id).catch(() => {})
    release(id)
    connection?.close()
  }
}
