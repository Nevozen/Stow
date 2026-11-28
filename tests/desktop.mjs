import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import process from 'node:process'
import { test } from 'node:test'
import { setTimeout as delay } from 'node:timers/promises'

async function waitFor(probe, description) {
  const deadline = Date.now() + 15_000
  while (Date.now() < deadline) {
    const result = await probe()
    if (result) return result
    await delay(100)
  }
  throw new Error(`Timed out waiting for ${description}`)
}

async function availablePort() {
  const server = createServer().listen(0, '127.0.0.1')
  await once(server, 'listening')
  const { port } = server.address()
  await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()))
  return port
}

async function startDesktop(directory) {
  const port = await availablePort()
  const app = spawn(process.env.STOW_TEST_EXE ?? 'src-tauri/target/debug/stow.exe', [], {
    env: {
      ...process.env,
      WEBVIEW2_USER_DATA_FOLDER: join(directory, 'webview'),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-address=127.0.0.1 --remote-debugging-port=${port}`,
    },
    stdio: 'inherit',
  })
  let spawnError
  app.on('error', (error) => { spawnError = error })
  let socket
  const stop = async () => {
    socket?.close()
    if (app.pid && app.exitCode === null && app.signalCode === null) {
      const exited = once(app, 'exit')
      app.kill()
      await exited
    }
  }

  try {
    const targets = await waitFor(async () => {
      if (spawnError) throw spawnError
      if (app.exitCode !== null) throw new Error(`Stow exited with code ${app.exitCode}`)
      try {
        const response = await globalThis.fetch(`http://127.0.0.1:${port}/json/list`, {
          signal: AbortSignal.timeout(1000),
        })
        const pages = await response.json()
        return pages.find(({ type, url }) => type === 'page' && url.startsWith('http://tauri.localhost'))
      } catch {
        return null
      }
    }, 'the Stow WebView2 page')
    socket = new WebSocket(targets.webSocketDebuggerUrl)
    await once(socket, 'open')
    let id = 0
    const send = (method, params) => new Promise((resolve, reject) => {
      const requestId = ++id
      const timer = globalThis.setTimeout(() => {
        socket.removeEventListener('message', onMessage)
        reject(new Error(`${method} timed out`))
      }, 5000)
      function onMessage(event) {
        const response = JSON.parse(event.data)
        if (response.id !== requestId) return
        globalThis.clearTimeout(timer)
        socket.removeEventListener('message', onMessage)
        if (response.error) reject(new Error(response.error.message))
        else resolve(response.result)
      }
      socket.addEventListener('message', onMessage)
      socket.send(JSON.stringify({ id: requestId, method, params }))
    })
    return {
      stop,
      send,
      evaluate: async (expression) => {
        const { result, exceptionDetails } = await send('Runtime.evaluate', {
          expression, returnByValue: true, awaitPromise: true,
        })
        if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text)
        return result.value
      },
    }
  } catch (error) {
    await stop()
    throw error
  }
}

test('Windows desktop opens the local Batches workspace and reaches Tauri IPC', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'stow-desktop-'))
  try {
    const app = await startDesktop(directory)
    try {
      assert.equal(await waitFor(() => app.evaluate('document.querySelector("h1")?.textContent'), 'Batches'), 'Batches')
      assert.match(await waitFor(() => app.evaluate('document.querySelector(".sidebar-foot")?.textContent'), 'native version'), /^Version \d+\.\d+\.\d+/)
      assert.equal(await app.evaluate('document.querySelector("h2").textContent'), 'No batches yet')
    } finally {
      await app.stop()
    }
  } finally {
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})
