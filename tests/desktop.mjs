import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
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
      STOW_TEST_DATA_DIR: join(directory, 'library'),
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

async function click(app, label) {
  await waitFor(() => app.evaluate(`(() => {
    const control = [...document.querySelectorAll('button, input[type="checkbox"]')].find(
      (node) => node.checkVisibility() && !node.disabled && (node.getAttribute('aria-label') ?? node.textContent.trim()) === ${JSON.stringify(label)}
    )
    if (!control) return false
    control.focus()
    control.click()
    return true
  })()`), label)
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
  await app.send('Input.dispatchKeyEvent', { type: 'keyDown', key, code: key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code })
  await app.send('Input.dispatchKeyEvent', { type: 'keyUp', key, code: key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code })
}

async function textAppears(app, selector, value) {
  await waitFor(() => app.evaluate(`Array.from(document.querySelectorAll(${JSON.stringify(selector)})).some(
    (node) => node.textContent.includes(${JSON.stringify(value)}))`), value)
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
    await screenshot(app, 'library-light')

    await click(app, 'Settings')
    await waitFor(() => app.evaluate(`(() => {
      const select = document.querySelector('#theme')
      if (!select) return false
      select.value = 'dark'
      select.dispatchEvent(new Event('change', { bubbles: true }))
      return true
    })()`), 'theme setting')
    await waitFor(() => app.evaluate('document.documentElement.dataset.theme === "dark"'), 'dark theme')
    await app.stop()

    app = await startDesktop(directory)
    await textAppears(app, '.batch-row', 'Batch 2')
    await click(app, 'Course archives')
    await waitFor(() => app.evaluate('document.querySelectorAll(".card-layout .link-row").length === 5'), 'five persisted cards')
    assert.equal(await app.evaluate('document.querySelector(".link-row .item-label").textContent.includes("Lecture two")'), true)
    assert.equal(await app.evaluate('document.documentElement.dataset.theme'), 'dark')
    await app.send('Emulation.setDeviceMetricsOverride', { width: 800, height: 520, deviceScaleFactor: 1, mobile: false })
    assert.equal(await app.evaluate('document.querySelector(".main-pane").scrollWidth <= document.querySelector(".main-pane").clientWidth'), true)
    await screenshot(app, 'library-dark-narrow')
    assert.equal(connections, 0)
  } finally {
    await app?.stop()
    await new Promise((resolve) => server.close(resolve))
    await rm(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 })
  }
})
