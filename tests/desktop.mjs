import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { cp, mkdir, mkdtemp, readdir, readFile, realpath, rm, unlink, writeFile } from 'node:fs/promises'
import { createServer as httpServer } from 'node:http'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import process from 'node:process'
import { after, test } from 'node:test'
import { setTimeout as delay } from 'node:timers/promises'
import { URL } from 'node:url'

async function waitFor(probe, description, timeout = 15_000) {
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) {
    const result = await Promise.resolve().then(probe).catch((error) => {
      throw new Error(`Waiting for ${description}: ${error.message}`, { cause: error })
    })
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

async function connectDevTools(url) {
  const socket = new WebSocket(url)
  await once(socket, 'open')
  let id = 0
  const send = (method, params) => new Promise((resolve, reject) => {
    const requestId = ++id
    const timer = globalThis.setTimeout(() => {
      socket.removeEventListener('message', onMessage)
      reject(new Error(`${method} timed out`))
    }, 15_000)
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
  const evaluate = async (expression) => {
    const { result, exceptionDetails } = await send('Runtime.evaluate', {
      expression, returnByValue: true, awaitPromise: true,
    })
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text)
    return result.value
  }
  return { send, evaluate, disconnect: () => socket.close() }
}

async function startDesktop(directory, env = {}, args = [], { attach = true } = {}) {
  const port = await availablePort()
  const profile = await mkdtemp(join(directory, 'webview-'))
  const app = spawn(process.env.STOW_TEST_EXE ?? 'src-tauri/target/debug/stow.exe', args, {
    env: {
      ...process.env,
      ...env,
      STOW_TEST_DATA_DIR: join(directory, 'library'),
      STOW_TEST_WEBVIEW_DIR: profile,
      // Tauri ignores an absolute dataDirectory from config, so without this
      // the test WebView would share the real app's profile and localStorage.
      WEBVIEW2_USER_DATA_FOLDER: profile,
      STOW_TEST_DEVTOOLS_PORT: String(port),
    },
    stdio: 'inherit',
  })
  let spawnError
  app.on('error', (error) => { spawnError = error })
  let devTools
  const stop = async () => {
    devTools?.disconnect()
    if (app.pid && app.exitCode === null && app.signalCode === null) {
      const exited = once(app, 'exit')
      app.kill()
      await exited
    }
  }

  // WebView2 processes started for this copy of Stow; none exist until its window opens.
  const webviews = () => Number(execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
    `@(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -like '*${profile.replaceAll("'", "''")}*' }).Count`],
  { timeout: 10000, encoding: 'utf8' }).trim())
  const running = () => app.exitCode === null && app.signalCode === null
  const connect = async () => { try {
    let diagnosis = 'no DevTools response'
    const targets = await waitFor(async () => {
      if (spawnError) throw spawnError
      if (app.exitCode !== null) throw new Error(`Stow exited with code ${app.exitCode}`)
      try {
        const response = await globalThis.fetch(`http://127.0.0.1:${port}/json/list`, {
          signal: AbortSignal.timeout(1000),
        })
        const pages = await response.json()
        diagnosis = `DevTools targets: ${pages.map(({ type, url }) => `${type} at ${new URL(url).origin}`).join(', ')}`
        return pages.find(({ type, url, title }) => type === 'page' &&
          (title === 'Stow' || /^(https?:\/\/tauri\.localhost|tauri:\/\/localhost)(\/|$)/.test(url)))
      } catch (error) {
        diagnosis = error.cause?.code ?? error.message
        return null
      }
    }, 'the Stow WebView2 page', 35_000).catch((error) => {
      throw new Error(`${error.message} (${diagnosis})`)
    })
    devTools = await connectDevTools(targets.webSocketDebuggerUrl)
    await waitFor(() => devTools.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'), 'the Tauri IPC bridge')
    return {
      ...devTools,
      stop,
      requestClose: () => execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
        `if (-not (Get-Process -Id ${app.pid}).CloseMainWindow()) { exit 1 }`], { timeout: 5000 }),
      requestQuit: () => devTools.evaluate('window.__TAURI_INTERNALS__.invoke("quit_app")').catch(() => undefined),
      running,
      webviews,
      windowVisible: () => {
        const script = `Add-Type -Name User32Window -Namespace Win32 -MemberDefinition '[System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; } [System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr hWnd, out RECT rect); [System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr hWnd);'; ` +
          `$h = (Get-Process -Id ${app.pid} -ErrorAction SilentlyContinue).MainWindowHandle; ` +
          `$type = [Win32.User32Window].GetNestedType("RECT"); $rect = [Activator]::CreateInstance($type); ` +
          `[void][Win32.User32Window]::GetWindowRect($h, [ref]$rect); ` +
          `[Win32.User32Window]::IsWindowVisible($h) -and ($rect.Right - $rect.Left) -gt 100 -and ($rect.Bottom - $rect.Top) -gt 100`
        return execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {
          timeout: 5000, encoding: 'utf8',
        }).trim() === 'True'
      },
      waitForExit: async () => {
        await waitFor(() => app.exitCode !== null || app.signalCode !== null, 'Stow to exit')
        assert.equal(app.exitCode, 0)
      },
    }
  } catch (error) {
    await stop()
    throw error
  } }
  if (attach) return connect()
  await waitFor(() => {
    if (spawnError) throw spawnError
    if (!running()) throw new Error(`Stow exited with code ${app.exitCode}`)
    return app.pid !== undefined
  }, 'Stow to start')
  return { stop, running, webviews, attach: connect }
}

async function click(app, label, defer = false) {
  await waitFor(() => app.evaluate(`(() => {
    const control = [...document.querySelectorAll('button, input[type="checkbox"]')].find(
      (node) => node.checkVisibility() && !node.disabled && (node.getAttribute('aria-label') ?? node.textContent.trim()) === ${JSON.stringify(label)}
    )
    if (!control) return false
    control.focus()
    if (${defer}) setTimeout(() => control.click(), 100)
    else control.click()
    return true
  })()`), label)
}

async function clickSegment(app, label) {
  await waitFor(() => app.evaluate(`(() => {
    const control = [...document.querySelectorAll('[role="radiogroup"][aria-label="Filter downloads"] button')].find(
      (node) => node.checkVisibility() && node.textContent.trim().split(' ')[0] === ${JSON.stringify(label)}
    )
    if (!control) return false
    control.click()
    return true
  })()`), label)
}

async function clickDialogButton(app, label) {
  await waitFor(() => app.evaluate(`(() => {
    const control = [...document.querySelectorAll('dialog[open] button')].find(
      (node) => node.checkVisibility() && !node.disabled && node.textContent.trim() === ${JSON.stringify(label)}
    )
    if (!control) return false
    control.click()
    return true
  })()`), label)
}

// Every isolated copy of Stow writes its startup entry under its own throwaway key.
const registryBefore = stowTestRegistryKeys()
after(() => {
  for (const key of stowTestRegistryKeys().filter((key) => !registryBefore.includes(key))) {
    try { execFileSync('reg.exe', ['delete', ['HKCU', 'Software', 'StowTests', key].join(String.fromCharCode(92)), '/f'], { stdio: 'ignore' }) } catch { void 0 }
  }
  if (registryBefore.length === 0 && stowTestRegistryKeys().length === 0) {
    try { execFileSync('reg.exe', ['delete', ['HKCU', 'Software', 'StowTests'].join(String.fromCharCode(92)), '/f'], { stdio: 'ignore' }) } catch { void 0 }
  }
})

function stowTestRegistryKeys() {
  try {
    return execFileSync('reg.exe', ['query', 'HKCU\\Software\\StowTests'], {
      encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'],
    }).split(/\r?\n/).map((line) => line.trim().split('\\').pop()).filter((line) => /^[0-9a-f]{8,16}$/.test(line))
  } catch {
    return []
  }
}

function startupRegistryValue(key) {
  try {
    const output = execFileSync('reg.exe', ['query', `HKCU\\Software\\StowTests\\${key}\\Run`, '/v', 'Stow'], {
      encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'],
    })
    return output.match(/^\s*Stow\s+REG_SZ\s+(.+)$/m)?.[1].trim() ?? null
  } catch {
    return null
  }
}

async function fill(app, selector, value) {
  await waitFor(() => app.evaluate(`(() => {
    const input = document.querySelector(${JSON.stringify(selector)})
    if (!input?.checkVisibility()) return false
    input.focus()
    input.select()
    return true
  })()`), selector)
  await app.send('Input.insertText', { text: value })
}

async function key(app, key, code) {
  const text = key === 'Enter' ? '\r' : ''
  await app.send('Input.dispatchKeyEvent', { type: 'keyDown', key, text, unmodifiedText: text,
    code: key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code })
  await app.send('Input.dispatchKeyEvent', { type: 'keyUp', key, code: key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code })
}

async function textAppears(app, selector, value) {
  await waitFor(() => app.evaluate(`Array.from(document.querySelectorAll(${JSON.stringify(selector)})).some(
    (node) => node.textContent.includes(${JSON.stringify(value)}))`), value)
}

async function completedRowAppears(app, filename) {
  await waitFor(() => app.evaluate(`[...document.querySelectorAll('.transfer-row')].some((node) =>
    node.textContent.includes(${JSON.stringify(filename)}) && Boolean(node.querySelector('.state-completed')))`),
  `${filename} to finish in Downloads`)
}

async function addLink(app, url, label = '') {
  await click(app, 'Add link')
  await fill(app, 'dialog[open] input[placeholder="https://example.com/file.zip"]', url)
  if (label) await fill(app, 'dialog[open] input[placeholder="Use the file name or host"]', label)
  await key(app, 'Enter', 13)
}

async function screenshot(app, name) {
  if (!process.env.STOW_CAPTURE_SCREENSHOTS) return
  await mkdir('test-results', { recursive: true })
  const { data } = await app.send('Page.captureScreenshot', { format: 'png' })
  await writeFile(join('test-results', `${name}.png`), globalThis.Buffer.from(data, 'base64'))
}

async function selectOption(app, selector, value) {
  await waitFor(() => app.evaluate(`(() => {
    const select = document.querySelector(${JSON.stringify(selector)})
    if (!select || select.disabled) return false
    select.value = ${JSON.stringify(value)}
    select.dispatchEvent(new Event('change', { bubbles: true }))
    return true
  })()`), selector)
}

function nativeMessenger(directory, extensionId) {
  const processHandle = spawn(process.env.STOW_TEST_EXE ?? 'src-tauri/target/debug/stow.exe', [
    `chrome-extension://${extensionId}/`, '--parent-window=0',
  ], {
    env: { ...process.env, STOW_TEST_DATA_DIR: join(directory, 'library') },
    stdio: ['pipe', 'pipe', 'inherit'],
    windowsHide: true,
  })
  const replies = []
  let failed
  let buffer = globalThis.Buffer.alloc(0)
  processHandle.on('error', (error) => { failed = error })
  processHandle.stdout.on('data', (chunk) => {
    buffer = globalThis.Buffer.concat([buffer, chunk])
    while (buffer.length >= 4) {
      const size = buffer.readUInt32LE()
      if (buffer.length < 4 + size) break
      replies.push(JSON.parse(buffer.toString('utf8', 4, 4 + size)))
      buffer = buffer.subarray(4 + size)
    }
  })
  return {
    async ask(message) {
      const body = globalThis.Buffer.from(JSON.stringify(message))
      const length = globalThis.Buffer.alloc(4)
      length.writeUInt32LE(body.length)
      processHandle.stdin.write(globalThis.Buffer.concat([length, body]))
      return waitFor(() => {
        if (failed) throw failed
        return replies.shift() ?? (processHandle.exitCode !== null
          ? Promise.reject(new Error(`Native host exited with code ${processHandle.exitCode}`))
          : undefined)
      }, `native messaging reply to ${message.type}`, 8000)
    },
    async stop() {
      if (processHandle.pid && processHandle.exitCode === null && processHandle.signalCode === null) {
        const exited = once(processHandle, 'exit')
        processHandle.kill()
        await exited
      }
    },
  }
}

test('Windows library saves and reopens links, order, selection layout and appearance', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'stow-desktop-'))
  let connections = 0
  const server = createServer((socket) => { connections += 1; socket.destroy() }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const fixture = `http://127.0.0.1:${server.address().port}`
  let app
  try {
    app = await startDesktop(directory)
    await textAppears(app, 'h2', 'No batches yet')
    await click(app, 'New batch')
    await fill(app, 'input[aria-label="Batch name"]', 'Course archives')
    await key(app, 'Enter', 13)
    await textAppears(app, 'h1', 'Course archives')
    await click(app, 'Batches')
    await click(app, 'New batch')
    await waitFor(() => app.evaluate('document.querySelector(\'input[aria-label="Batch name"]\')?.value === "Batch 2"'), 'automatic batch number')
    await key(app, 'Escape', 27)
    await textAppears(app, 'h1', 'Batch 2')
    await click(app, 'Batches')
    await click(app, 'Course archives')

    await click(app, 'Add link')
    await fill(app, 'dialog[open] input[placeholder="https://example.com/file.zip"]', 'file:///not-allowed')
    await key(app, 'Enter', 13)
    await textAppears(app, 'dialog [role="alert"]', 'valid HTTP or HTTPS')
    await key(app, 'Escape', 27)
    await waitFor(() => app.evaluate('document.activeElement.textContent.trim() === "Add link"'), 'focus restored to Add link')

    const entries = [
      [`${fixture}/lecture%20one.zip?token=PRIVATE_FIXTURE_TOKEN#keep`, 'Lecture one'],
      [`${fixture}/lecture-two.zip`, 'Lecture two'],
      [`${fixture}/notes.pdf`, 'Notes'],
      ['https://drive.google.com/file/d/example/view', 'Drive share'],
      ['https://www.mediafire.com/file/example/archive.zip/file', 'MediaFire share'],
    ]
    for (const [url, label] of entries) {
      await addLink(app, url, label)
      await textAppears(app, '.item-label', label)
    }
    await addLink(app, entries[0][0], 'Should not replace')
    await textAppears(app, 'dialog [role="alert"]', 'already in the batch')
    await click(app, 'Cancel')
    assert.equal(await app.evaluate('document.body.innerText.includes("PRIVATE_FIXTURE_TOKEN")'), false)

    await click(app, 'Select Lecture two')
    await click(app, 'Grid view')
    await textAppears(app, '.selection-bar', '1 selected')
    assert.equal(await app.evaluate('document.querySelector(\'input[aria-label="Select Lecture two"]\').checked'), true)
    await click(app, 'Actions for Lecture two')
    await click(app, 'Move up')
    await waitFor(() => app.evaluate('document.querySelector(".link-row .item-label").textContent.includes("Lecture two")'), 'persisted order')
    await click(app, 'Settings')
    await selectOption(app, '#theme', 'light')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "light"'), 'light theme')
    await selectOption(app, '#concurrency', '3')
    await click(app, 'Limit download speed')
    await waitFor(() => app.evaluate('document.querySelector("#speed-limit")?.value === "1048576"'), 'default speed limit')
    await selectOption(app, '#speed-limit', '524288')
    assert.equal((await app.evaluate('window.__TAURI_INTERNALS__.invoke("get_settings")')).speedLimit, 524288)
    await screenshot(app, 'settings-light')
    await click(app, 'Batches')
    await click(app, 'Course archives')
    await screenshot(app, 'library-light')

    await click(app, 'Add link')
    await click(app, 'Paste multiple links')
    await fill(app, 'dialog textarea', `${entries[0][0]}\nfile:///invalid\n${fixture}/bonus.zip\n${fixture}/excluded.zip`)
    await click(app, 'Review links')
    await textAppears(app, '.bulk-lines', 'Duplicate')
    await textAppears(app, '.bulk-lines', 'Invalid URL')
    await app.evaluate('document.querySelectorAll(".bulk-lines input")[3].click()')
    await click(app, 'Add 1 link')
    await textAppears(app, '.item-label', 'bonus.zip')

    await click(app, 'Settings')
    await selectOption(app, '#theme', 'dark')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "dark"'), 'dark theme')
    await app.requestQuit()
    await app.waitForExit()
    await app.stop()

    app = await startDesktop(directory)
    await textAppears(app, '.batch-row', 'Batch 2')
    await click(app, 'Course archives')
    await waitFor(() => app.evaluate('document.querySelectorAll(".card-layout .link-row").length === 6'), 'six persisted cards')
    assert.equal(await app.evaluate('document.querySelector(".link-row .item-label").textContent.includes("Lecture two")'), true)
    assert.equal(await app.evaluate('document.documentElement.dataset.theme'), 'dark')
    await app.send('Emulation.setDeviceMetricsOverride', { width: 800, height: 520, deviceScaleFactor: 1, mobile: false })
    assert.equal(await app.evaluate('document.querySelector(".main-pane").scrollWidth <= document.querySelector(".main-pane").clientWidth'), true)
    await screenshot(app, 'library-dark-narrow')
    await click(app, 'Settings')
    await waitFor(() => app.evaluate('document.querySelector("#concurrency")?.value === "3"'), 'persisted concurrency')
    assert.equal((await app.evaluate('window.__TAURI_INTERNALS__.invoke("get_settings")')).speedLimit, 524288)
    await screenshot(app, 'settings-dark')
    assert.equal(connections, 0)
  } finally {
    await app?.stop()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})


test('background launch stays hidden and Start with Windows follows the isolated registry', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'stow-startup-'))
  const before = stowTestRegistryKeys()
  let app
  let native
  let registryKey
  try {
    const tray = await startDesktop(directory, {}, ['--background'], { attach: false })
    app = tray
    registryKey = await waitFor(async () => {
      const keys = stowTestRegistryKeys()
      return keys.find((key) => !before.includes(key))
    }, 'the isolated startup registry key')
    const command = await waitFor(() => startupRegistryValue(registryKey), 'the startup command')
    assert.match(command, /stow\.exe" --background$/i)
    // In the tray Stow runs without a WebView at all, so it can't render in the background.
    await delay(2000)
    assert.equal(tray.running(), true)
    assert.equal(tray.webviews(), 0)

    // A browser catch opens the window, and the page picks up the prompt that opened it.
    native = nativeMessenger(directory, 'emlcbknngipddjejmjecjlnfmihoekga')
    assert.equal(await native.ask({ type: 'probe' }), 'match')
    assert.equal(await native.ask({ type: 'claim', origins: ['https://files.example'] }), 'hold')
    assert.equal(await native.ask({
      type: 'offer', origin: 'https://files.example', filename: 'tray-catch.zip', total: 64, received: 0, finished: false, controls: 2,
    }), 'wait')
    app = await tray.attach()
    assert.ok(tray.webviews() > 0)
    await textAppears(app, 'dialog[open] h2', 'Download with Stow?')
    await textAppears(app, 'dialog[open]', 'tray-catch.zip')
    await click(app, 'Keep in browser')
    await waitFor(async () => await native.ask({ type: 'poll' }) === 'leave', 'the browser to keep the download')
    await native.stop()
    assert.equal(app.windowVisible(), true)

    await click(app, 'Settings')
    await screenshot(app, 'settings-startup')
    await click(app, 'Start with Windows')
    await waitFor(() => startupRegistryValue(registryKey) === null, 'the startup command to be removed')

    // Closing to the tray hides the WebView too, so its page stops rendering.
    app.requestClose()
    await waitFor(() => app.evaluate('document.visibilityState === "hidden"'), 'the hidden page')
    assert.equal(app.windowVisible(), false)
    assert.equal(app.running(), true)

    // Isolated desktop builds intentionally disable single-instance.
    await app.requestQuit()
    await app.waitForExit()
  } finally {
    await native?.stop()
    await app?.stop()
    if (registryKey) {
      try { execFileSync('reg.exe', ['delete', ['HKCU', 'Software', 'StowTests', registryKey].join(String.fromCharCode(92)), '/f'], { stdio: 'ignore' }) } catch { void 0 }
    }
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})

test('update checks report current and available versions without installing a bad update', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'stow-updates-'))
  let version = '0.0.1'
  const installer = globalThis.Buffer.alloc(256, 23)
  let origin
  const server = httpServer((request, response) => {
    if (request.url === '/latest.json') {
      response.writeHead(200, { 'Content-Type': 'application/json' })
      response.end(JSON.stringify({
        version,
        notes: 'Fixture release notes',
        pub_date: '2026-11-29T00:00:00Z',
        platforms: {
          'windows-x86_64': {
            url: `${origin}/setup.exe`,
            signature: globalThis.Buffer.from('not a valid minisign signature').toString('base64'),
          },
        },
      }))
      return
    }
    if (request.url === '/setup.exe') {
      response.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Content-Length': installer.length })
      response.end(installer)
      return
    }
    response.writeHead(404).end()
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  origin = `http://127.0.0.1:${server.address().port}`
  let app
  try {
    app = await startDesktop(directory, { STOW_TEST_UPDATE_URL: `${origin}/latest.json` })
    await click(app, 'Settings')
    await click(app, 'Check for updates')
    await textAppears(app, 'dialog[open]', "You're up to date")
    await clickDialogButton(app, 'Close')

    version = '99.0.0'
    await click(app, 'Check for updates')
    await textAppears(app, 'dialog[open]', 'Stow 99.0.0 is available')
    await screenshot(app, 'update-available')
    await clickDialogButton(app, 'Update now')
    await textAppears(app, 'dialog[open] .error', "Stow couldn't download or verify this update")
    await clickDialogButton(app, 'Try again')
    await textAppears(app, 'dialog[open]', 'Stow 99.0.0 is available')
    await waitFor(() => app.evaluate(`(() => {
      const button = [...document.querySelectorAll('dialog[open] button')].find((node) => node.textContent.trim() === 'Not now')
      return !!button?.checkVisibility()
    })()`), 'the available update actions')
    assert.equal(app.running(), true)
    assert.equal(typeof await app.evaluate('window.__TAURI_INTERNALS__.invoke("get_settings")'), 'object')
    await clickDialogButton(app, 'Not now')
    await app.requestQuit()
    await app.waitForExit()
  } finally {
    await app?.stop()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})

test('browser handoff asks in Stow, tracks real bytes, and keeps the file in its batch', async () => {
  const extensionId = 'emlcbknngipddjejmjecjlnfmihoekga'
  const directory = await mkdtemp(join(tmpdir(), 'stow-handoff-'))
  let hits = 0
  const server = httpServer((_request, response) => {
    hits += 1
    response.writeHead(200, { 'Content-Type': 'text/html' })
    response.end('<!doctype html><title>Browser confirmation fixture</title>')
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const origin = `http://127.0.0.1:${server.address().port}`
  const filename = 'browser-owned.zip'
  const payload = globalThis.Buffer.alloc(64, 15)
  let app
  let native
  const invoke = (command, args = {}) => app.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  )
  try {
    app = await startDesktop(directory)
    await invoke('update_catch_downloads', { value: false })
    await textAppears(app, 'h2', 'No batches yet')
    await click(app, 'New batch')
    await fill(app, 'input[aria-label="Batch name"]', 'Browser files')
    await key(app, 'Enter', 13)
    await click(app, 'Add link')
    await fill(app, 'dialog[open] input[placeholder="https://example.com/file.zip"]', `${origin}/page`)
    await fill(app, 'dialog[open] input[placeholder="Use the file name or host"]', 'Course file')
    await click(app, 'Download now')
    await textAppears(app, 'dialog[open] h2', 'Continue download in browser?')
    assert.equal(hits, 1)

    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'status' }), 'ready')
    await native.stop()
    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'probe' }), 'leave')
    await native.stop()
    await click(app, 'Continue in browser')
    await waitFor(() => app.evaluate('!document.querySelector("dialog[open]")'), 'the browser handoff to arm')

    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'status' }), 'watching')
    await native.stop()
    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'probe' }), 'match')
    assert.equal(await native.ask({ type: 'claim', origins: ['https://different.example'] }), 'leave')
    await native.stop()

    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'probe' }), 'match')
    assert.equal(await native.ask({ type: 'claim', origins: [origin] }), 'hold')
    assert.equal(await native.ask({ type: 'offer', origin, filename, total: payload.length, received: 12, finished: false }), 'wait')
    await textAppears(app, 'dialog[open] h2', 'Download in Stow?')
    await textAppears(app, 'dialog[open]', filename)
    await screenshot(app, 'browser-handoff')
    assert.ok((await invoke('list_jobs')).every((job) => job.source === 'http'))
    await click(app, 'Download')
    await waitFor(async () => await native.ask({ type: 'poll' }) === 'run', 'approval of the browser download')
    assert.equal(await native.ask({ type: 'update', outcome: 'in_progress', paused: false, received: 32, total: payload.length }), 'run')
    await waitFor(() => app.evaluate('document.querySelector("progress[aria-label=\'Progress for Course file\']")?.value === 32'), 'browser progress in Stow')

    const path = join(directory, filename)
    await writeFile(path, payload)
    assert.equal(await native.ask({ type: 'update', outcome: 'complete', paused: false, received: payload.length,
      total: payload.length, size: payload.length, path: await realpath(path) }), 'done')
    await click(app, 'Downloads')
    await textAppears(app, '.transfer-row', 'Browser handoff')
    await textAppears(app, '.transfer-row', filename)
    assert.equal(await app.evaluate(`Boolean([...document.querySelectorAll('.transfer-row')].find(
      (node) => node.textContent.includes(${JSON.stringify(filename)}))?.querySelector('.state-completed'))`), true)
    assert.equal(await app.evaluate(`![...document.querySelectorAll('button')].some(
      (node) => node.getAttribute('aria-label') === 'Completed')`), true)
    await clickSegment(app, 'Completed')
    await textAppears(app, '.transfer-row', filename)
    assert.deepEqual(await readFile(path), payload)
    const [batch] = await invoke('list_batches')
    assert.equal(batch.completedCount, 1)

    await app.requestQuit()
    await app.waitForExit()
    app = await startDesktop(directory)
    await click(app, 'Downloads')
    await textAppears(app, '.transfer-row', filename)
    assert.equal(hits, 1)
    const job = (await invoke('list_jobs')).find((job) => job.source === 'browser')
    assert.equal(job.state, 'completed')
    assert.equal(job.downloadedBytes, payload.length)
  } finally {
    await native?.stop()
    await app?.stop()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})

test('browser catching offers download now and add to batch without arming', async () => {
  const extensionId = 'emlcbknngipddjejmjecjlnfmihoekga'
  const directory = await mkdtemp(join(tmpdir(), 'stow-catch-'))
  const filename = 'caught-now.bin'
  const batchFilename = 'caught-batch.bin'
  const payload = globalThis.Buffer.from(Uint8Array.from({ length: 128 * 1024 }, (_, index) => index % 251))
  const server = httpServer((request, response) => {
    if (!request.url?.startsWith('/file')) {
      response.writeHead(404).end()
      return
    }
    if (request.headers.cookie !== 'session=fixture') {
      response.writeHead(403, { 'Content-Type': 'text/html' }).end('Sign in first.')
      return
    }
    response.writeHead(200, {
      'Content-Type': 'application/octet-stream',
      'Content-Disposition': `attachment; filename="${filename}"`,
      'Content-Length': payload.length,
    })
    response.end(payload)
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const origin = `http://127.0.0.1:${server.address().port}`
  let app
  let native
  const invoke = (command, args = {}) => app.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  )
  const offer = async (name) => {
    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'probe' }), 'match')
    assert.equal(await native.ask({ type: 'claim', origins: [origin] }), 'hold')
    assert.equal(await native.ask({
      type: 'offer', origin, filename: name, total: payload.length, received: 8, finished: false, controls: 2,
    }), 'wait')
  }
  const transfer = async (path) => {
    await waitFor(async () => await native.ask({ type: 'poll' }) === 'send', 'the transfer request')
    return native.ask({
      type: 'transfer', url: `${origin}${path}`, original: `${origin}/before-redirect`, referrer: origin,
      userAgent: 'stow-fixture/1.0', cookie: 'session=fixture',
    })
  }
  try {
    app = await startDesktop(directory)
    await textAppears(app, 'h2', 'No batches yet')

    await offer(filename)
    await textAppears(app, 'dialog[open] h2', 'Download with Stow?')
    await textAppears(app, 'dialog[open]', filename)
    await screenshot(app, 'catch-download-offer')
    await click(app, 'Download now')
    assert.equal(await transfer('/file?which=now'), 'wait')
    await waitFor(async () => await native.ask({ type: 'poll' }) === 'release', 'takeover adoption')
    await waitFor(async () => (await invoke('list_jobs')).some((job) => job.state === 'completed' && job.filename === filename),
      'the caught download to complete')
    await click(app, 'Downloads')
    await textAppears(app, '.transfer-row', filename)
    await click(app, 'Clear completed')
    await textAppears(app, 'dialog[open]', 'Files stay on disk and their saved links become downloadable again.')
    await click(app, 'Remove from list')
    await waitFor(async () => !(await invoke('list_jobs')).some((job) => job.filename === filename), 'the completed transfer to clear')
    assert.deepEqual(await readFile(join(directory, 'library', 'downloads', filename)), payload)
    assert.equal((await invoke('list_batches')).length, 0)
    await native.stop()

    await offer(batchFilename)
    await textAppears(app, 'dialog[open] h2', 'Download with Stow?')
    await click(app, 'Add to batch')
    await textAppears(app, 'dialog[open] h2', 'Add to batch')
    assert.equal(await app.evaluate('document.querySelector(\'input[aria-label="Batch name"]\')?.value'), 'Batch 1')
    await screenshot(app, 'catch-add-to-batch')
    await click(app, 'Add to batch')
    await waitFor(() => app.evaluate('document.querySelector("h1")?.textContent === "Batch 1"'), 'the new batch page')
    assert.equal(await transfer('/file?which=batch'), 'release')
    await textAppears(app, '.item-label', batchFilename)
    const [batch] = await invoke('list_batches')
    assert.equal(batch.name, 'Batch 1')
    assert.equal((await invoke('batch_detail', { id: batch.id })).items.length, 1)
    assert.equal((await invoke('list_jobs')).filter((job) => job.filename === batchFilename).length, 0)
    await native.stop()

    await click(app, 'Settings')
    await click(app, 'Catch browser downloads')
    await waitFor(async () => (await invoke('get_settings')).catchDownloads === false, 'catching off')
    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'probe' }), 'leave')
    await native.stop()
  } finally {
    await native?.stop()
    await app?.stop()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})

test('first run offers browser downloads and connects Stow to the browsers in one click', async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), 'stow-setup-')))
  const extensionId = 'emlcbknngipddjejmjecjlnfmihoekga'
  let app
  let native
  try {
    app = await startDesktop(directory, { STOW_TEST_BROWSERS: 'chrome,edge' })
    await textAppears(app, 'dialog[open] h2', 'Download from sites that need your browser?')
    await click(app, 'Set up')
    await textAppears(app, 'dialog[open] h2', 'Set up browser downloads')
    await click(app, 'Connect')
    await textAppears(app, 'dialog[open]', 'Connected to Google Chrome and Microsoft Edge.')

    const manifest = JSON.parse(await readFile(join(directory, 'library', 'browser-host.json'), 'utf8'))
    assert.equal(manifest.name, 'com.nevozen.stow')
    assert.equal(manifest.path, resolve(process.env.STOW_TEST_EXE ?? 'src-tauri/target/debug/stow.exe'))
    assert.deepEqual(manifest.allowed_origins, [`chrome-extension://${extensionId}/`])
    const registry = execFileSync('reg.exe', ['query', 'HKCU\\Software\\StowTests', '/s'], { encoding: 'utf8' })
    assert.match(registry, /Google\\Chrome\\NativeMessagingHosts\\com\.nevozen\.stow/)
    assert.match(registry, /Microsoft\\Edge\\NativeMessagingHosts\\com\.nevozen\.stow/)
    assert.doesNotMatch(registry, /Chromium\\NativeMessagingHosts/, 'Brave is not installed here')

    const folder = await app.evaluate('document.querySelector("dialog[open] .setup-path")?.textContent')
    assert.ok(folder?.endsWith('browser-extension') && !folder.startsWith('\\\\?\\'), `bundled extension folder: ${folder}`)
    assert.equal(JSON.parse(await readFile(join(folder, 'manifest.json'), 'utf8')).name, 'Stow Browser Handoff')
    await textAppears(app, 'dialog[open] .setup-waiting', 'Waiting for the extension')
    await screenshot(app, 'handoff-setup')

    // A freshly loaded companion says hello; the dialog confirms it.
    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'status' }), 'catching')
    await textAppears(app, 'dialog[open] .setup-done', 'all set')
    await screenshot(app, 'handoff-setup-done')
    await click(app, 'Done')

    await click(app, 'Settings')
    await textAppears(app, '.settings-row', 'Connected to Google Chrome and Microsoft Edge.')
    await textAppears(app, '.settings-row button', 'Set up again')
  } finally {
    await native?.stop()
    await app?.stop()
    try {
      execFileSync('reg.exe', ['delete', 'HKCU\\Software\\StowTests', '/f'], { stdio: 'ignore' })
    } catch {
      // Nothing was registered.
    }
    await rm(directory, { recursive: true, force: true, maxRetries: 12, retryDelay: 250 })
  }
})

test('protocol v2 hands the confirmed download to Stow with cookies, then pauses and resumes', async () => {
  const extensionId = 'emlcbknngipddjejmjecjlnfmihoekga'
  const directory = await mkdtemp(join(tmpdir(), 'stow-takeover-'))
  const filename = 'takeover.bin'
  const payload = globalThis.Buffer.from(Uint8Array.from({ length: 256 * 1024 }, (_, index) => index % 251))
  const seen = []
  const server = httpServer((request, response) => {
    if (request.url === '/confirm') {
      response.writeHead(200, { 'Content-Type': 'text/html' })
      response.end('<!doctype html><title>Takeover confirmation fixture</title>')
      return
    }
    if (request.url !== '/file') {
      response.writeHead(404).end()
      return
    }
    if (request.headers.cookie !== 'session=fixture') {
      response.writeHead(403, { 'Content-Type': 'text/html' }).end('Sign in first.')
      return
    }
    const offset = Number(request.headers.range?.match(/^bytes=(\d+)-$/)?.[1] ?? 0)
    seen.push(offset)
    const headers = {
      'Content-Type': 'application/octet-stream',
      'Content-Length': payload.length - offset,
      'Accept-Ranges': 'bytes',
      ETag: '"takeover-v1"',
    }
    if (offset > 0) {
      assert.equal(request.headers['if-range'], '"takeover-v1"')
      headers['Content-Range'] = `bytes ${offset}-${payload.length - 1}/${payload.length}`
      response.writeHead(206, headers)
      response.end(payload.subarray(offset))
      return
    }
    headers['Content-Disposition'] = `attachment; filename="${filename}"`
    response.writeHead(200, headers)
    response.write(payload.subarray(0, 64 * 1024))
    // The rest is withheld: pausing interrupts this response, resuming re-asks
    // for the remainder with a Range request.
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const origin = `http://127.0.0.1:${server.address().port}`
  const dest = join(directory, 'library', 'downloads')
  let app
  let native
  const invoke = (command, args = {}) => app.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  )
  try {
    app = await startDesktop(directory)
    await textAppears(app, 'h2', 'No batches yet')
    await click(app, 'New batch')
    await fill(app, 'input[aria-label="Batch name"]', 'Takeover files')
    await key(app, 'Enter', 13)
    await click(app, 'Add link')
    await fill(app, 'dialog[open] input[placeholder="https://example.com/file.zip"]', `${origin}/confirm`)
    await fill(app, 'dialog[open] input[placeholder="Use the file name or host"]', 'Takeover file')
    await click(app, 'Download now')
    await textAppears(app, 'dialog[open] h2', 'Continue download in browser?')
    await click(app, 'Continue in browser')
    await waitFor(() => app.evaluate('!document.querySelector("dialog[open]")'), 'the browser handoff to arm')

    native = nativeMessenger(directory, extensionId)
    assert.equal(await native.ask({ type: 'probe' }), 'match')
    assert.equal(await native.ask({ type: 'claim', origins: [origin] }), 'hold')
    assert.equal(await native.ask({
      type: 'offer', origin, filename, total: payload.length, received: 16, finished: false, controls: 2,
    }), 'wait')
    await textAppears(app, 'dialog[open] h2', 'Download in Stow?')
    await fill(app, 'input[aria-label="File name"]', 'takeover-renamed.bin')
    await selectOption(app, 'select[aria-label="Priority"]', 'high')
    await screenshot(app, 'browser-prompt')
    await click(app, 'Download')
    await waitFor(async () => await native.ask({ type: 'poll' }) === 'send', 'the transfer request')
    assert.equal(await native.ask({
      type: 'transfer', url: `${origin}/file`, referrer: origin,
      userAgent: 'stow-fixture/1.0', cookie: 'session=fixture',
    }), 'wait')
    await waitFor(async () => await native.ask({ type: 'poll' }) === 'release', 'takeover adoption')

    await click(app, 'Downloads')
    const running = await waitFor(async () => (await invoke('list_jobs')).find(
      (job) => job.state === 'downloading' && job.downloadedBytes > 0,
    ), 'the adopted download')
    assert.equal(running.source, 'http')
    assert.equal(running.canPause, true)
    await screenshot(app, 'takeover')
    await click(app, 'Pause Takeover file')
    const paused = await waitFor(async () => (await invoke('list_jobs')).find(
      (job) => job.id === running.id && job.state === 'paused' && job.canResume,
    ), 'the paused takeover')
    assert.ok(paused.downloadedBytes >= 64 * 1024)
    await click(app, 'Resume Takeover file')
    const completed = await waitFor(async () => (await invoke('list_jobs')).find(
      (job) => job.id === running.id && job.state === 'completed',
    ), 'the completed takeover')
    assert.equal(completed.filename, 'takeover-renamed.bin')
    assert.equal(completed.priority, 'high')
    assert.deepEqual(await readFile(join(dest, 'takeover-renamed.bin')), payload)
    assert.deepEqual(seen.filter((offset) => offset > 0), [paused.downloadedBytes])
    assert.deepEqual((await invoke('list_jobs')).filter((job) => job.source === 'browser'), [])
  } finally {
    await native?.stop()
    await app?.stop()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})

// A companion that was loaded a moment ago may miss download events and
// native messages until the browser finishes registering its listeners.
const settleCompanion = () => delay(5000)

async function browserHandoffFixture(name, registry, exe) {
  const browserTag = name.toLowerCase()
  const directory = await realpath(await mkdtemp(join(tmpdir(), `stow-${browserTag}-`)))
  const profile = join(directory, 'profile')
  const extension = join(directory, 'extension')
  const downloads = join(directory, 'downloads')
  const host = `com.nevozen.stow.test_${randomUUID().replaceAll('-', '')}`
  const keyName = `HKCU\\Software\\${registry}\\NativeMessagingHosts\\${host}`
  const hostManifest = join(directory, 'host.json')
  const extensionId = 'emlcbknngipddjejmjecjlnfmihoekga'
  const filename = 'authorized-fixture.bin'
  const payload = globalThis.Buffer.alloc(512 * 1024, 0x5a)
  let registered = false
  let requests = 0
  let app
  let browser
  let page
  let popup

  const server = httpServer((request, response) => {
    if (request.url === '/confirm') {
      response.setHeader('Set-Cookie', 'fixture=authorized; HttpOnly; SameSite=Lax; Path=/')
      response.writeHead(200, { 'Content-Type': 'text/html' })
      response.end(`<!doctype html><form action="/file">
        <input type="hidden" name="confirmed" value="yes">
        <button type="submit">Tetap download</button>
      </form>`)
      return
    }
    if (request.url !== '/file?confirmed=yes') {
      response.writeHead(404).end()
      return
    }
    requests += 1
    if (request.headers.cookie !== 'fixture=authorized') {
      response.writeHead(403, { 'Content-Type': 'text/html' })
      response.end('Sign in first.')
      return
    }
    response.writeHead(200, {
      'Content-Type': 'application/octet-stream',
      'Content-Disposition': `attachment; filename="${filename}"`,
      'Content-Length': payload.length,
    })
    if (requests === 1) {
      // The browser's own attempt stalls after a first chunk; Stow takes
      // the confirmed URL over with the browser's cookie and cancels it.
      response.write(payload.subarray(0, 128 * 1024))
      return
    }
    response.end(payload)
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const site = `http://127.0.0.1:${server.address().port}/confirm`

  try {
    await mkdir(join(profile, 'Default'), { recursive: true })
    await mkdir(downloads)
    await writeFile(join(profile, 'Default', 'Preferences'), JSON.stringify({
      download: { default_directory: downloads, prompt_for_download: false },
    }))
    await cp('browser-extension', extension, { recursive: true })
    const handoff = join(extension, 'handoff.js')
    await writeFile(handoff, (await readFile(handoff, 'utf8')).replace("'com.nevozen.stow'", `'${host}'`))
    await writeFile(hostManifest, JSON.stringify({
      name: host, description: 'Isolated Stow test host', type: 'stdio',
      path: resolve(process.env.STOW_TEST_EXE ?? 'src-tauri/target/debug/stow.exe'),
      allowed_origins: [`chrome-extension://${extensionId}/`],
    }))
    execFileSync('reg.exe', ['add', keyName, '/ve', '/t', 'REG_SZ', '/d', hostManifest, '/f'])
    registered = true

    app = await startDesktop(directory)
    await textAppears(app, 'h2', 'No batches yet')
    await click(app, 'New batch')
    await fill(app, 'input[aria-label="Batch name"]', `${name} test`)
    await key(app, 'Enter', 13)
    await click(app, 'Add link')
    await fill(app, 'dialog[open] input[placeholder="https://example.com/file.zip"]', site)
    await click(app, 'Download now')
    await textAppears(app, 'dialog[open] h2', 'Continue download in browser?')
    await click(app, 'Continue in browser')

    browser = spawn(exe, [`--user-data-dir=${profile}`, `--load-extension=${extension}`,
      '--no-first-run', '--headless=new', '--disable-background-networking', '--remote-debugging-port=0', site], {
      env: { ...process.env, STOW_TEST_DATA_DIR: join(directory, 'library') },
      stdio: 'ignore',
    })
    let browserError
    browser.on('error', (error) => { browserError = error })
    const { base, siteTarget } = await waitFor(async () => {
      if (browserError) throw browserError
      if (browser.exitCode !== null) throw new Error(`${name} exited with ${browser.exitCode}`)
      try {
        const [port] = (await readFile(join(profile, 'DevToolsActivePort'), 'utf8')).trim().split('\n')
        const base = `http://127.0.0.1:${port}`
        const targets = await (await globalThis.fetch(`${base}/json/list`)).json()
        if (!targets.some(({ url }) => url === `chrome-extension://${extensionId}/worker.js`)) return null
        const siteTarget = targets.find(({ url, type }) => type === 'page' && url === site)
        return siteTarget && { base, siteTarget }
      } catch {
        return null
      }
    }, `the isolated ${name} profile and Stow companion`)
    page = await connectDevTools(siteTarget.webSocketDebuggerUrl)
    await settleCompanion()
    const popupUrl = `chrome-extension://${extensionId}/popup.html`
    const popupResponse = await globalThis.fetch(`${base}/json/new?${encodeURIComponent(popupUrl)}`, { method: 'PUT' })
    assert.ok(popupResponse.ok)
    const popupTarget = await popupResponse.json()
    popup = await connectDevTools(popupTarget.webSocketDebuggerUrl)
    await textAppears(popup, '#state', 'Waiting for a download')
      .catch(async (error) => {
        const result = await popup.evaluate(`chrome.runtime.sendNativeMessage(${JSON.stringify(host)}, {type: "status"})
          .catch((error) => error.message)`)
        throw new Error(`${error.message} (${name} host: ${result})`, { cause: error })
      })
    if (process.env.STOW_CAPTURE_SCREENSHOTS) {
      await popup.send('Emulation.setDeviceMetricsOverride', { width: 288, height: 200, deviceScaleFactor: 1, mobile: false })
      await screenshot(popup, `browser-connection-${browserTag}`)
    }
    assert.equal(requests, 0)
    await page.send('Runtime.evaluate', {
      expression: 'document.querySelector("button").click()', userGesture: true,
    })
    await textAppears(app, 'dialog[open] h2', 'Download in Stow?')
    assert.equal(requests, 1)
    await click(popup, 'Check again')
    await textAppears(popup, '#state', 'Handoff in progress')
    await screenshot(app, `browser-handoff-${browserTag}`)
    await click(app, 'Download')
    await waitFor(() => app.evaluate('!document.querySelector("dialog[open]")'), 'the Stow prompt to close')
    await click(app, 'Downloads')
    await completedRowAppears(app, filename)
      .catch(async (error) => {
        const browserState = await popup.evaluate(`chrome.downloads.search({}).then((items) => items.map(
          ({ state, paused, danger, bytesReceived, error }) => ({ state, paused, danger, bytesReceived, error })))`)
        throw new Error(`${error.message} (${name}: ${JSON.stringify(browserState)})`, { cause: error })
      })
    assert.deepEqual(await readFile(join(directory, 'library', 'downloads', filename)), payload)
    assert.equal(requests, 2, 'one browser attempt, then one Stow takeover')
    await waitFor(async () => !(await readdir(downloads)).includes(filename), `the cancelled ${name} copy to disappear`)
    // The popup only refreshes on Check again, and the companion may still
    // be wrapping up the handoff the first time.
    await waitFor(async () => {
      await click(popup, 'Check again')
      await delay(300)
      return popup.evaluate('document.querySelector("#state")?.textContent.includes("Connected")')
    }, 'Connected').catch(async (error) => {
      throw new Error(`${error.message} (popup: ${JSON.stringify(await popup.evaluate('document.body.innerText'))})`, { cause: error })
    })

    await app.stop()
    await click(popup, 'Check again')
    await textAppears(popup, '#state', 'Stow unavailable')
  } finally {
    popup?.disconnect()
    page?.disconnect()
    if (browser?.pid && browser.exitCode === null && browser.signalCode === null) {
      const exited = once(browser, 'exit')
      browser.kill()
      await exited
    }
    if (registered) execFileSync('reg.exe', ['delete', keyName, '/f'])
    await app?.stop()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 12, retryDelay: 250 })
  }
}

async function browserCatchFixture(name, registry, exe, { askWhereToSave = false } = {}) {
  const browserTag = name.toLowerCase()
  const directory = await realpath(await mkdtemp(join(tmpdir(), `stow-catch-${browserTag}-`)))
  const profile = join(directory, 'profile')
  const extension = join(directory, 'extension')
  const downloads = join(directory, 'downloads')
  const host = `com.nevozen.stow.test_${randomUUID().replaceAll('-', '')}`
  const keyName = `HKCU\\Software\\${registry}\\NativeMessagingHosts\\${host}`
  const hostManifest = join(directory, 'host.json')
  const extensionId = 'emlcbknngipddjejmjecjlnfmihoekga'
  const filename = 'plain-attachment.bin'
  const payload = globalThis.Buffer.alloc(256 * 1024, 0x33)
  let registered = false
  let requests = 0
  let app
  let browser
  let page

  const server = httpServer((request, response) => {
    if (request.url === '/page') {
      response.writeHead(200, { 'Content-Type': 'text/html' })
      response.end(`<!doctype html><a id="file" href="/file">Plain attachment</a>`)
      return
    }
    if (request.url !== '/file') {
      response.writeHead(404).end()
      return
    }
    requests += 1
    response.writeHead(200, {
      'Content-Type': 'application/octet-stream',
      'Content-Disposition': `attachment; filename="${filename}"`,
      'Content-Length': payload.length,
    })
    if (requests === 1) {
      response.write(payload.subarray(0, 64 * 1024))
      return
    }
    response.end(payload)
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const site = `http://127.0.0.1:${server.address().port}/page`

  try {
    await mkdir(join(profile, 'Default'), { recursive: true })
    await mkdir(downloads)
    await writeFile(join(profile, 'Default', 'Preferences'), JSON.stringify({
      download: { default_directory: downloads, prompt_for_download: askWhereToSave },
    }))
    await cp('browser-extension', extension, { recursive: true })
    const handoff = join(extension, 'handoff.js')
    await writeFile(handoff, (await readFile(handoff, 'utf8')).replace("'com.nevozen.stow'", `'${host}'`))
    await writeFile(hostManifest, JSON.stringify({
      name: host, description: 'Isolated Stow test host', type: 'stdio',
      path: resolve(process.env.STOW_TEST_EXE ?? 'src-tauri/target/debug/stow.exe'),
      allowed_origins: [`chrome-extension://${extensionId}/`],
    }))
    execFileSync('reg.exe', ['add', keyName, '/ve', '/t', 'REG_SZ', '/d', hostManifest, '/f'])
    registered = true

    app = await startDesktop(directory)
    await textAppears(app, 'h2', 'No batches yet')
    browser = spawn(exe, [`--user-data-dir=${profile}`, `--load-extension=${extension}`,
      '--no-first-run', '--headless=new', '--disable-background-networking', '--remote-debugging-port=0', site], {
      env: { ...process.env, STOW_TEST_DATA_DIR: join(directory, 'library') },
      stdio: 'ignore',
    })
    let browserError
    browser.on('error', (error) => { browserError = error })
    const browserTargets = async () => {
      const [port] = (await readFile(join(profile, 'DevToolsActivePort'), 'utf8')).trim().split('\n')
      return (await globalThis.fetch(`http://127.0.0.1:${port}/json/list`)).json()
    }
    const isCompanion = ({ url }) => url === `chrome-extension://${extensionId}/worker.js`
    // Ask the companion's worker, starting a fresh DevTools session so the
    // test never keeps the worker awake between steps.
    const companion = async (expression) => {
      const target = (await browserTargets()).find(isCompanion)
      if (!target) return 'the companion worker is not running'
      const connection = await connectDevTools(target.webSocketDebuggerUrl)
      try {
        return await connection.evaluate(expression)
      } finally {
        connection.disconnect()
      }
    }
    const siteTarget = await waitFor(async () => {
      if (browserError) throw browserError
      if (browser.exitCode !== null) throw new Error(`${name} exited with ${browser.exitCode}`)
      try {
        const targets = await browserTargets()
        return targets.some(isCompanion) && targets.find(({ url, type }) => type === 'page' && url === site)
      } catch {
        return null
      }
    }, `the isolated ${name} profile and Stow companion`)
    page = await connectDevTools(siteTarget.webSocketDebuggerUrl)
    await waitFor(() => page.evaluate('document.readyState === "complete" && Boolean(document.querySelector("#file"))'),
      'the fixture link')
    if (askWhereToSave) {
      // The usual case: the companion's worker is asleep and the download wakes it.
      await waitFor(async () => !(await browserTargets()).some(isCompanion), 'the companion worker to go idle', 90_000)
    } else {
      await settleCompanion()
    }
    await page.send('Runtime.evaluate', {
      expression: 'document.querySelector("#file").click()', userGesture: true,
    })
    await textAppears(app, 'dialog[open] h2', 'Download with Stow?')
      .catch(async (error) => {
        const browserState = await companion(`chrome.downloads.search({}).then((items) => items.map(
          ({ state, paused, danger, bytesReceived, error, mime, url, finalUrl, filename }) =>
            ({ state, paused, danger, bytesReceived, error, mime, url, finalUrl, filename })))`)
        throw new Error(`${error.message} (${name}: ${JSON.stringify(browserState)}; requests ${requests}; page ${await page.evaluate("location.href").catch(() => "unavailable")})`, { cause: error })
      })
    await textAppears(app, 'dialog[open]', filename)
    if (askWhereToSave) {
      // The browser asks where to save only after choosing the target file;
      // while Stow asks, that step stays held so no Save As dialog opens.
      await delay(1000)
      assert.deepEqual(await companion('chrome.downloads.search({}).then((items) => items.map(({ filename }) => filename))'), [''],
        `${name} reached its Save As step while Stow was asking`)
    }
    // The prompt says where Download now saves the file and lets the user pick another folder.
    await textAppears(app, 'dialog[open] .save-to-path', join(directory, 'library', 'downloads'))
    await screenshot(app, `browser-catch-${browserTag}`)
    await click(app, 'Download now')
    await waitFor(() => app.evaluate('!document.querySelector("dialog[open]")'), 'the catch prompt to close')
    await click(app, 'Downloads')
    await completedRowAppears(app, filename)
      .catch(async (error) => {
        const browserState = await companion(`chrome.downloads.search({}).then((items) => items.map(
          ({ state, paused, danger, bytesReceived, error }) => ({ state, paused, danger, bytesReceived, error })))`).catch(() => 'unavailable')
        const jobs = await app.evaluate(`window.__TAURI_INTERNALS__.invoke('list_jobs').catch((error) => String(error))`)
        const pageText = await app.evaluate(`document.body.innerText`)
        throw new Error(`${error.message} (${name}: ${JSON.stringify(browserState)}; jobs ${JSON.stringify(jobs)}; page ${JSON.stringify(pageText)}; requests ${requests})`, { cause: error })
      })
    assert.deepEqual(await readFile(join(directory, 'library', 'downloads', filename)), payload)
    assert.equal(requests, 2, 'one browser attempt, then one Stow takeover')
    await waitFor(async () => !(await readdir(downloads)).includes(filename), `the cancelled ${name} copy to disappear`)
  } finally {
    page?.disconnect()
    if (browser?.pid && browser.exitCode === null && browser.signalCode === null) {
      const exited = once(browser, 'exit')
      browser.kill()
      await exited
    }
    if (registered) execFileSync('reg.exe', ['delete', keyName, '/f'])
    await app?.stop()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 12, retryDelay: 250 })
  }
}

for (const [name, registry, exe] of [
  ['Edge', 'Microsoft\\Edge', process.env.STOW_TEST_EDGE],
  ['Brave', 'Chromium', process.env.STOW_TEST_BRAVE],
]) {
  test(`${name} hands a site-confirmed attachment to Stow and saves it once`, { skip: !exe },
    () => browserHandoffFixture(name, registry, exe))
  test(`${name} catches a plain attachment without arming`, { skip: !exe },
    () => browserCatchFixture(name, registry, exe))
  test(`${name} keeps its Save As dialog closed while Stow asks`, { skip: !exe },
    () => browserCatchFixture(name, registry, exe, { askWhereToSave: true }))
}

test('direct transfers write and resume real bytes, keep parts across restarts and never restart silently', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'stow-transfers-'))
  const payload = globalThis.Buffer.from(Uint8Array.from({ length: 512 * 1024 }, (_, index) => index % 251))
  const requests = []
  let finishUnknown
  const server = httpServer((request, response) => {
    requests.push({ path: request.url, range: request.headers.range })
    if (request.url === '/unknown.bin') {
      response.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Transfer-Encoding': 'chunked' })
      response.write(payload.subarray(0, 8192))
      finishUnknown = () => response.end(payload.subarray(8192))
      return
    }
    if (request.url === '/page') {
      response.writeHead(200, { 'Content-Type': 'application/octet-stream' })
      response.end('<!doctype HTML><html><body>Please sign in</body></html>')
      return
    }
    if (request.url === '/missing') {
      response.writeHead(404).end()
      return
    }
    const offset = Number(request.headers.range?.match(/^bytes=(\d+)-$/)?.[1] ?? 0)
    const headers = {
      'Content-Type': 'application/octet-stream',
      'Content-Length': payload.length - offset,
      'Accept-Ranges': 'bytes',
      ETag: '"fixture-v1"',
    }
    if (offset > 0) {
      assert.equal(request.headers['if-range'], '"fixture-v1"')
      headers['Content-Range'] = `bytes ${offset}-${payload.length - 1}/${payload.length}`
    }
    if (request.url.startsWith('/direct')) headers['Content-Disposition'] = 'attachment; filename="report.zip"'
    response.writeHead(offset ? 206 : 200, headers)
    if (request.url.startsWith('/direct') || offset) response.end(payload.subarray(offset))
    else response.write(payload.subarray(0, 8192))
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const origin = `http://127.0.0.1:${server.address().port}`
  const dest = join(directory, 'library', 'downloads')
  let app
  const call = (command, args = {}) => app.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  ).catch((error) => {
    throw new Error(`${command}: ${error.message}`, { cause: error })
  })
  const job = (itemId, predicate) => waitFor(async () => (await call('list_jobs')).find(
    (entry) => entry.itemId === itemId && predicate(entry),
  ), 'transfer state')
  try {
    app = await startDesktop(directory)
    await textAppears(app, 'h2', 'No batches yet')
    await click(app, 'Settings')
    await selectOption(app, '#theme', 'light')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "light"'), 'light theme')
    await click(app, 'Batches')
    await click(app, 'New batch')
    await waitFor(() => app.evaluate('document.querySelector(\'input[aria-label="Batch name"]\')?.value === "Batch 1"'), 'new batch')
    const [batch] = await call('list_batches')
    const add = (path, label) => call('add_link', { batchId: batch.id, url: `${origin}${path}`, label, allowDuplicate: false })
    const [direct, slow, page, missing, canceled, interrupted] = await Promise.all([
      add('/direct.zip', 'Direct'), add('/slow.zip', 'Slow'), add('/page', 'Landing'),
      add('/missing', 'Missing'), add('/cancel.zip', 'Cancel'), add('/interrupt.zip', 'Interrupt'),
    ])
    assert.equal(requests.length, 0)
    assert.deepEqual(await call('list_jobs'), [])
    await writeFile(join(dest, 'report.zip'), 'do not overwrite')

    await click(app, 'Batches')
    await click(app, 'Batch 1')
    await click(app, 'Download Direct')
    const completed = await job(direct.id, (entry) => entry.state === 'completed')
    assert.equal(completed.filename, 'report (1).zip')
    assert.deepEqual(await readFile(join(dest, completed.filename)), payload)
    assert.equal(await readFile(join(dest, 'report.zip'), 'utf8'), 'do not overwrite')
    assert.deepEqual(requests.map(({ path }) => path), ['/direct.zip'])
    await click(app, 'Downloads')
    await clickSegment(app, 'Completed')
    await textAppears(app, '.transfer-row', 'report (1).zip')
    await screenshot(app, 'completed')
    await click(app, 'Open report (1).zip')
    await textAppears(app, 'dialog[open]', 'Only open files you trust')
    await click(app, 'Cancel')
    await click(app, 'Batches')
    await click(app, 'Batch 1')

    await click(app, 'Select Slow')
    await click(app, 'Download selected')
    await textAppears(app, 'dialog', '1 link with unknown size')
    await click(app, 'Start downloads')
    const running = await job(slow.id, (entry) => entry.state === 'downloading' && entry.canPause && entry.resumable)
    assert.ok(running.downloadedBytes > 0 && running.downloadedBytes < payload.length)
    assert.equal((await call('start_item', { itemId: slow.id, intent: 'start' })).started, 0)
    await click(app, 'Downloads')
    await waitFor(() => app.evaluate('document.querySelector("progress[aria-label=\'Progress for Slow\']")?.value > 0'), 'real progress')
    await screenshot(app, 'downloads')
    await click(app, 'Pause Slow')
    const paused = await job(slow.id, (entry) => entry.state === 'paused')
    await screenshot(app, 'downloads-paused')
    await click(app, 'Settings')
    await selectOption(app, '#theme', 'dark')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "dark"'), 'dark theme')
    await click(app, 'Downloads')
    await app.send('Emulation.setDeviceMetricsOverride', { width: 800, height: 520, deviceScaleFactor: 1, mobile: false })
    assert.equal(await app.evaluate('document.querySelector(".main-pane").scrollWidth <= document.querySelector(".main-pane").clientWidth'), true)
    await screenshot(app, 'downloads-narrow')
    await app.send('Emulation.clearDeviceMetricsOverride')
    await screenshot(app, 'downloads-dark')
    await click(app, 'Resume all')
    const resumed = await job(slow.id, (entry) => entry.state === 'completed')
    assert.equal(resumed.id, paused.id)
    assert.deepEqual(await readFile(join(dest, resumed.filename)), payload)
    assert.ok(requests.some(({ path, range }) => path === '/slow.zip' && range === `bytes=${paused.downloadedBytes}-`))

    await click(app, 'Batches')
    await click(app, 'Batch 1')
    await click(app, 'Download all')
    await textAppears(app, 'dialog[open]', '4 eligible links')
    await textAppears(app, 'dialog[open]', '2 links skipped')
    await click(app, 'Cancel')
    const start = (item) => call('start_item', { itemId: item.id, intent: 'start' })
    await start(page)
    await start(missing)
    assert.equal((await job(page.id, (entry) => entry.state === 'requires_browser')).filename, null)
    assert.match((await job(missing.id, (entry) => entry.state === 'failed')).message, /could not find/)

    const unknown = await add('/unknown.bin', 'Unknown length')
    await start(unknown)
    const streaming = await job(unknown.id, (entry) => entry.state === 'downloading' && entry.downloadedBytes > 0)
    assert.equal(streaming.totalBytes, null)
    assert.equal(streaming.resumable, false)
    assert.equal(streaming.canPause, true)
    finishUnknown()
    const actual = await job(unknown.id, (entry) => entry.state === 'completed')
    assert.equal(actual.totalBytes, payload.length)
    assert.deepEqual(await readFile(join(dest, actual.filename)), payload)

    await call('update_concurrency', { value: 1 })
    await start(canceled)
    const canceling = await job(canceled.id, (entry) => entry.state === 'downloading' && entry.downloadedBytes > 0)
    await start(interrupted)
    await job(interrupted.id, (entry) => entry.state === 'queued')
    const ineligible = await call('preview_batch', { batchId: batch.id, ids: [direct.id, canceled.id, interrupted.id] })
    assert.deepEqual(ineligible.ids, [])
    assert.equal(ineligible.skipped, 3)
    assert.ok(requests.every(({ path }) => path !== '/interrupt.zip'))
    await call('cancel_job', { id: canceling.id })
    assert.equal((await job(canceled.id, (entry) => entry.state === 'canceled')).filename, null)
    const retryable = await call('preview_batch', { batchId: batch.id, ids: [canceled.id] })
    assert.equal(retryable.knownBytes, payload.length)
    assert.equal(retryable.unknownCount, 0)
    const stopping = await job(interrupted.id, (entry) => entry.state === 'downloading' && entry.downloadedBytes > 0)
    app.requestClose()
    await delay(500)
    assert.equal(app.running(), true)
    assert.equal(app.windowVisible(), false)
    await app.requestQuit()
    await textAppears(app, 'dialog[open] h2', 'Stop downloads and quit?')
    assert.equal(await app.evaluate('document.visibilityState'), 'visible')
    await click(app, 'Keep Stow open')
    await job(interrupted.id, (entry) => entry.state === 'downloading')
    await click(app, 'Downloads')
    await click(app, 'Pause all')
    await app.evaluate(`(() => {
      const dialog = document.querySelector('dialog[open]')
      if (dialog) [...dialog.querySelectorAll('button')].find((button) => button.textContent.trim() === 'Pause all')?.click()
    })()`)
    await job(interrupted.id, (entry) => entry.state === 'paused')
    await click(app, 'Batches')
    await app.requestQuit()
    await click(app, 'Stop and quit', true)
    await app.waitForExit()
    assert.equal((await readdir(dest)).filter((name) => name.endsWith('.part')).length, 1,
      'the paused download keeps its part for Resume after quitting')
    const count = requests.length
    app = await startDesktop(directory)
    await job(interrupted.id, (entry) => entry.state === 'interrupted')
    await click(app, 'Settings')
    await selectOption(app, '#theme', 'dark')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "dark"'), 'dark theme')
    await delay(700)
    assert.equal(requests.length, count)
    assert.equal((await call('batch_detail', { id: batch.id })).batch.completedCount, 3)
    await click(app, 'Downloads')
    await textAppears(app, '.transfer-row', 'kept, Resume continues from here')
    await screenshot(app, 'downloads-resume')
    await click(app, 'Resume Interrupt')
    const continued = await job(interrupted.id, (entry) => entry.state === 'completed')
    assert.equal(continued.id, stopping.id, 'Resume continues the same job')
    assert.equal(requests.length, count + 1)
    assert.match(requests.at(-1).range ?? '', /^bytes=[1-9]\d*-$/)
    assert.deepEqual(await readFile(join(dest, continued.filename)), payload)
    assert.ok((await readdir(dest)).every((name) => !name.endsWith('.part')))
    await call('rename_link', { id: direct.id, label: 'Renamed direct link' })
    await call('remove_link', { id: direct.id })
    assert.deepEqual(await readFile(join(dest, completed.filename)), payload)
    await click(app, 'Downloads')
    await clickSegment(app, 'Completed')
    await textAppears(app, '.transfer-row', 'Link removed')
    await unlink(join(dest, completed.filename))
    await textAppears(app, '.transfer-row', 'File missing')
    await screenshot(app, 'completed-dark')
    assert.equal((await call('list_jobs')).find(({ id }) => id === completed.id).state, 'completed')
  } finally {
    await app?.stop()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})

async function contextMenu(app, rowText) {
  await waitFor(() => app.evaluate(`(() => {
    const row = [...document.querySelectorAll('.transfer-row, .batch-row')].find(
      (node) => node.checkVisibility() && node.textContent.includes(${JSON.stringify(rowText)}))
    if (!row) return false
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 240, clientY: 240 }))
    return true
  })()`), `context menu on ${rowText}`)
}

test('download manager power: sort, gauge, context menus, rename/delete, grid', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'stow-power-'))
  const payload = globalThis.Buffer.from(Uint8Array.from({ length: 48 * 1024 }, (_, index) => index % 251))
  const held = []
  const server = httpServer((request, response) => {
    if (request.url === '/hold-a.zip' || request.url === '/hold-b.zip' || request.url === '/hold-c.zip') {
      response.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Content-Length': payload.length })
      held.push(response)
      return
    }
    if (request.url === '/tool.exe' || request.url === '/small.zip') {
      response.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Content-Length': payload.length })
      response.end(payload)
      return
    }
    response.writeHead(404).end()
  }).listen(0, '127.0.0.1')
  await once(server, 'listening')
  const origin = `http://127.0.0.1:${server.address().port}`
  const dest = join(directory, 'library', 'downloads')
  const thumbnail = join(directory, 'cover.png')
  await writeFile(thumbnail, globalThis.Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64'))
  let app
  const call = (command, args = {}) => app.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  ).catch((error) => {
    throw new Error(`${command}: ${error.message}`, { cause: error })
  })
  const rowOrder = () => app.evaluate(
    `[...document.querySelectorAll('.transfer-row .transfer-title .truncate')].map((node) => node.textContent.trim())`,
  )
  try {
    app = await startDesktop(directory)
    await textAppears(app, 'h2', 'No batches yet')
    await click(app, 'New batch')
    await key(app, 'Enter', 13)
    const [batch] = await call('list_batches')
    const add = (path, label) => call('add_link', { batchId: batch.id, url: `${origin}${path}`, label, allowDuplicate: false })
    const [holdB, holdA, holdC, small, tool] = await Promise.all([
      add('/hold-b.zip', 'b sort'), add('/hold-a.zip', 'a sort'), add('/hold-c.zip', 'c sort'),
      add('/small.zip', 'file one'), add('/tool.exe', 'tool program'),
    ])
    await mkdir(dest, { recursive: true })
    await writeFile(join(dest, 'taken.zip'), 'keep me')

    // Settings: connections select persists.
    await click(app, 'Settings')
    await selectOption(app, '#theme', 'light')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "light"'), 'light theme')
    await selectOption(app, '#connections', '4')
    await waitFor(async () => (await call('get_settings')).connections === 4, 'connections setting')
    await selectOption(app, '#connections', '8')
    assert.ok(await app.evaluate('[...document.querySelectorAll("button")].some((node) => node.textContent.includes("Forget sessions"))'), 'Forget sessions control')
    await screenshot(app, 'settings-light')

    // Speed-limit gauge: Unlimited fills everything, a limit reads mid-scale.
    await call('update_concurrency', { value: 1 })
    await click(app, 'Downloads')
    await waitFor(() => app.evaluate('document.querySelector(".gauge-wrap")?.dataset.fraction === "1.00"'), 'unlimited gauge')
    await click(app, 'Download speed limit')
    await click(app, '256 KiB/s')
    await waitFor(() => app.evaluate(`(() => {
      const fraction = Number(document.querySelector('.gauge-wrap')?.dataset.fraction)
      return fraction > 0.2 && fraction < 0.6
    })()`), 'gauge mid-scale at 256 KiB/s')
    await delay(850) // let the gauge tween settle before capturing
    await screenshot(app, 'downloads-limit-light')
    await click(app, 'Download speed limit')
    await waitFor(() => app.evaluate(`(() => {
      const panel = document.querySelector('.speed-panel')
      if (!panel?.checkVisibility()) return false
      ;[...panel.querySelectorAll('button')].find((button) => button.textContent.trim() === 'Unlimited')?.click()
      return true
    })()`), 'the Unlimited option')
    await waitFor(() => app.evaluate('document.querySelector(".gauge-wrap")?.dataset.fraction === "1.00"'), 'unlimited gauge again')

    // Sort: name ascending then descending.
    for (const item of [holdB, holdA, holdC]) await call('start_item', { itemId: item.id, intent: 'start' })
    await waitFor(async () => (await call('list_jobs')).length >= 3, 'three transfers listed')
    await click(app, 'Batches')
    await click(app, 'Downloads')
    await selectOption(app, 'select[aria-label="Sort downloads"]', 'name')
    assert.deepEqual(await rowOrder(), ['c sort', 'b sort', 'a sort'])
    await click(app, 'Sort descending')
    await waitFor(async () => (await rowOrder()).join() === 'a sort,b sort,c sort', 'name ascending')
    await delay(850)
    await screenshot(app, 'downloads-sort-light')
    await click(app, 'Sort ascending')

    // Context menu: priority on a queued job.
    await contextMenu(app, 'a sort')
    await screenshot(app, 'context-downloads-light')
    await click(app, 'High')
    await waitFor(async () => (await call('list_jobs')).some(
      (entry) => entry.itemId === holdA.id && entry.priority === 'high',
    ), 'high priority on the queued job')
    await textAppears(app, '.priority-chip', 'High')

    const ids = (await call('list_jobs')).map(({ id }) => id)
    for (const id of ids) await call('cancel_job', { id })
    await call('update_concurrency', { value: 3 })

    // Completed files: rename via context menu, collision error, exe confirm, recycle delete.
    await call('start_item', { itemId: small.id, intent: 'start' })
    await call('start_item', { itemId: tool.id, intent: 'start' })
    await waitFor(async () => (await call('list_jobs')).filter((entry) => entry.state === 'completed').length === 2,
      'two completed files')
    await click(app, 'Downloads')
    await clickSegment(app, 'Completed')
    await textAppears(app, '.transfer-row', 'small.zip')

    await contextMenu(app, 'small.zip')
    await screenshot(app, 'context-completed-light')
    await click(app, 'Rename…')
    await screenshot(app, 'rename-dialog-light')
    await fill(app, 'dialog[open] input[aria-label="File name"]', 'renamed-one.zip')
    await key(app, 'Enter', 13)
    await waitFor(() => app.evaluate('!document.querySelector("dialog[open]")'), 'rename dialog to close')
    assert.deepEqual(await readFile(join(dest, 'renamed-one.zip')), payload)
    await textAppears(app, '.transfer-row', 'renamed-one.zip')

    await contextMenu(app, 'tool.exe')
    await click(app, 'Rename…')
    await fill(app, 'dialog[open] input[aria-label="File name"]', 'taken.zip')
    await key(app, 'Enter', 13)
    await textAppears(app, 'dialog [role="alert"]', 'already exists')
    await key(app, 'Escape', 27)

    // Double-click a program file keeps the trust confirm.
    await app.evaluate(`(() => {
      const row = [...document.querySelectorAll('.transfer-row')].find((node) => node.textContent.includes('tool.exe'))
      row.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    })()`)
    await textAppears(app, 'dialog[open]', 'Only open files you trust')
    await click(app, 'Cancel')

    await contextMenu(app, 'renamed-one.zip')
    await click(app, 'Delete file…')
    await textAppears(app, 'dialog[open]', 'Recycle Bin')
    await click(app, 'Delete file')
    await waitFor(async () => !(await readdir(dest)).includes('renamed-one.zip'), 'file recycled and row removed')
    await waitFor(() => app.evaluate('![...document.querySelectorAll(".transfer-row")].some((node) => node.textContent.includes("renamed-one.zip"))'), 'row removed')

    // Overview: grid toggle + thumbnail.
    await click(app, 'Batches')
    await click(app, 'Grid view')
    await waitFor(() => app.evaluate('document.querySelectorAll(".batch-card").length > 0'), 'grid cards')
    await call('test_set_batch_thumbnail', { batchId: batch.id, path: thumbnail })
    await click(app, 'Downloads')
    await click(app, 'Batches')
    await waitFor(() => app.evaluate('!!document.querySelector(".batch-card img")'), 'thumbnail cover')
    await screenshot(app, 'overview-grid-light')

    // Dark variants for the screenshot set.
    await click(app, 'Settings')
    await selectOption(app, '#theme', 'dark')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "dark"'), 'dark theme')
    await click(app, 'Downloads')
    await clickSegment(app, 'Completed')
    await contextMenu(app, 'tool.exe')
    await screenshot(app, 'context-completed-dark')
    await click(app, 'Rename…')
    await screenshot(app, 'rename-dialog-dark')
    await key(app, 'Escape', 27)
    await waitFor(() => app.evaluate('!document.querySelector("dialog[open]")'), 'rename dialog closed')
    await click(app, 'Downloads')
    await clickSegment(app, 'All')
    await contextMenu(app, 'a sort')
    await delay(850)
    await screenshot(app, 'context-downloads-dark')
    await key(app, 'Escape', 27)
    await click(app, 'Download speed limit')
    await click(app, '256 KiB/s')
    await waitFor(() => app.evaluate(`(() => {
      const fraction = Number(document.querySelector('.gauge-wrap')?.dataset.fraction)
      return fraction > 0.2 && fraction < 0.6
    })()`), 'gauge mid-scale in dark')
    await delay(850)
    await screenshot(app, 'downloads-limit-dark')
    await click(app, 'Batches')
    await screenshot(app, 'overview-grid-dark')

    await click(app, 'List view')
    await waitFor(() => app.evaluate('!document.querySelector(".batch-card")'), 'list rows back')
    await click(app, 'Grid view')
    await waitFor(async () => (await call('get_settings')).overviewLayout === 'grid', 'grid layout saved')

    await app.stop()
    app = await startDesktop(directory)
    await click(app, 'Batches')
    await waitFor(() => app.evaluate('document.querySelectorAll(".batch-card").length > 0'), 'grid layout persisted')
  } finally {
    for (const response of held) response.end()
    await app?.stop()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})

