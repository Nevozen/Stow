const HOST = 'com.nevozen.stow'
const int = (value) => Number.isSafeInteger(value) && value >= 0
const delay = (ms) => new Promise((resolve) => globalThis.setTimeout(resolve, ms))

function origin(value) {
  try {
    const url = new URL(value)
    if (['http:', 'https:'].includes(url.protocol) && !url.username && !url.password) return url.origin
  } catch {
    // Some downloads have an empty referrer.
  }
  return undefined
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
    if (['ready', 'watching', 'busy'].includes(status)) return status
  } catch {
    // A host that is missing or cannot be started leaves the browser in charge.
  } finally {
    connection?.close()
  }
  return 'unavailable'
}

export async function follow(api, id, wait = delay) {
  const { downloads } = api
  const item = async () => (await downloads.search({ id }))[0]
  let connection
  let pausedForStow = false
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
    let action = await connection.ask({
      type: 'offer',
      origin: fileOrigin,
      filename: current.filename?.split(/[\\/]/).pop() || '',
      finished: current.state === 'complete',
      ...status(current),
    })
    while (action === 'wait') {
      await wait(400)
      action = await connection.ask({ type: 'poll' })
    }

    let cancelSent = false
    while (action === 'run' || action === 'cancel') {
      if (action === 'cancel' && !cancelSent) {
        pausedForStow = false
        cancelSent = true
        await downloads.cancel(id)
      } else if (action === 'run' && pausedForStow) {
        pausedForStow = false
        await downloads.resume(id).catch(() => {})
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
    connection?.close()
  }
}
