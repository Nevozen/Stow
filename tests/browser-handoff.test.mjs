import assert from 'node:assert/strict'
import { test } from 'node:test'
import { connectionStatus, follow, holdFilename, isNewDownload } from '../browser-extension/handoff.js'

const task = {
  id: 13, state: 'in_progress', danger: 'safe', paused: false, incognito: false,
  url: 'https://drive.usercontent.google.com/download?id=fixture-only',
  referrer: 'https://drive.google.com/confirm?token=never-send-this',
  filename: 'C:\\Fixture\\course.zip', bytesReceived: 12, totalBytes: 64,
  mime: 'application/zip',
}

function mock(answer, initial = {}) {
  const item = { ...task, ...initial }
  const trace = []
  let receive
  const api = {
    runtime: {
      connectNative(host) {
        assert.equal(host, 'com.nevozen.stow')
        return {
          onMessage: { addListener: (callback) => { receive = callback } },
          onDisconnect: { addListener() {} },
          postMessage(message) {
            if ('origin' in message) assert.ok(!message.origin.includes('?'))
            assert.ok(!JSON.stringify(message).includes('never-send-this'))
            trace.push(message)
            receive(answer(message, item))
          },
          disconnect() { trace.push('disconnect') },
        }
      },
    },
    downloads: {
      async search({ id }) {
        assert.equal(id, item.id)
        trace.push('search')
        return [item]
      },
      async pause() { item.paused = true; trace.push('pause') },
      async resume() { item.paused = false; trace.push('resume') },
      async cancel() { item.state = 'interrupted'; trace.push('cancel') },
      async erase() { trace.push('erase') },
    },
    cookies: {
      async getAll({ url }) {
        assert.equal(url, item.finalUrl || item.url)
        return [{ name: 'session', value: 'abc' }, { name: 'token', value: 'xyz' }]
      },
    },
  }
  return { api, trace }
}

test('an ordinary browser download is not read or paused when Stow is not armed', async () => {
  const { api, trace } = mock(() => 'leave')
  await follow(api, task.id, async () => {})
  assert.deepEqual(trace, [{ type: 'probe' }, 'disconnect'])
})

test('checking the connection sends no download metadata and does not read or pause downloads', async () => {
  for (const [reply, expected] of [
    ['ready', 'ready'], ['watching', 'watching'], ['busy', 'busy'], ['catching', 'catching'], ['leave', 'unavailable'],
  ]) {
    const { api, trace } = mock(() => reply)
    assert.equal(await connectionStatus(api), expected)
    assert.deepEqual(trace, [{ type: 'status' }, 'disconnect'])
  }
})

test('Chrome is paused before the offer, then resumed and tracked only after confirmation', async () => {
  const { api, trace } = mock((message, item) => {
    switch (message.type) {
      case 'probe': return 'match'
      case 'claim':
        assert.deepEqual(message.origins, ['https://drive.usercontent.google.com', 'https://drive.google.com'])
        return 'hold'
      case 'offer':
        assert.equal(item.paused, true)
        assert.equal(message.filename, 'course.zip')
        assert.equal(message.path, undefined)
        assert.equal(message.total, 64)
        return 'wait'
      case 'poll': return 'run'
      case 'update':
        assert.equal(item.paused, false)
        if (item.state === 'in_progress') {
          assert.equal(message.received, 12)
          assert.equal(message.path, undefined)
          item.state = 'complete'
          item.bytesReceived = item.fileSize = 64
          return 'run'
        }
        assert.equal(message.path, item.filename)
        return 'done'
      default: return 'leave'
    }
  })
  await follow(api, task.id, async () => {})
  const steps = trace.map((event) => event.type ?? event)
  assert.ok(steps.indexOf('pause') < steps.indexOf('offer'))
  assert.ok(steps.indexOf('poll') < steps.indexOf('resume'))
  assert.equal(steps.filter((event) => event === 'update').length, 2)
})

test('declining restores only a pause made by the companion and does not add history', async () => {
  for (const alreadyPaused of [false, true]) {
    const { api, trace } = mock(({ type }) => ({ probe: 'match', claim: 'hold', offer: 'wait', poll: 'leave' })[type],
      { paused: alreadyPaused })
    await follow(api, task.id, async () => {})
    assert.equal(trace.includes('resume'), !alreadyPaused)
    assert.ok(!trace.some(({ type }) => type === 'update'))
  }
})

test('a completed browser download can be recorded without requesting or resuming it again', async () => {
  const { api, trace } = mock(({ type }) => ({ probe: 'match', claim: 'hold', offer: 'wait', poll: 'run', update: 'done' })[type],
    { state: 'complete', bytesReceived: 64, fileSize: 64 })
  await follow(api, task.id, async () => {})
  assert.ok(trace.find(({ type }) => type === 'offer').finished)
  assert.equal(trace.find(({ type }) => type === 'update').path, task.filename)
  assert.ok(!trace.includes('pause') && !trace.includes('resume'))
})

test('cancel goes to the browser without resuming a held download', async () => {
  const { api, trace } = mock(({ type }) => ({ probe: 'match', claim: 'hold', offer: 'wait', poll: 'cancel', update: 'done' })[type])
  await follow(api, task.id, async () => {})
  assert.ok(trace.includes('cancel'))
  assert.ok(!trace.includes('resume'))
  assert.equal(trace.find(({ type }) => type === 'update').outcome, 'interrupted')
})

test('a v2 companion sends the confirmed URL with cookies and erases the browser copy on release', async () => {
  let polls = 0
  const { api, trace } = mock((message, item) => {
    switch (message.type) {
      case 'probe': return 'match'
      case 'claim': return 'hold'
      case 'offer':
        assert.equal(message.controls, 2)
        assert.equal(item.paused, true)
        return 'wait'
      case 'poll': return ++polls === 1 ? 'send' : 'release'
      case 'transfer':
        assert.equal(message.url, item.url)
        assert.equal(message.original, item.url)
        assert.equal(message.referrer, 'https://drive.google.com')
        assert.equal(message.userAgent, navigator.userAgent)
        assert.equal(message.cookie, 'session=abc; token=xyz')
        return 'wait'
      default: return 'leave'
    }
  })
  await follow(api, task.id, async () => {})
  const transfer = trace.find(({ type }) => type === 'transfer')
  assert.equal(transfer.original, task.url)
  assert.equal(transfer.referrer, 'https://drive.google.com')
  const steps = trace.map((event) => event.type ?? event)
  assert.ok(steps.indexOf('transfer') < steps.indexOf('cancel'))
  assert.ok(steps.indexOf('cancel') < steps.indexOf('erase'))
  assert.ok(!steps.includes('resume') && !steps.some(({ type }) => type === 'update'))
})

test('a rejected v2 takeover falls back to tracking with pause and resume control', async () => {
  let polls = 0
  let updates = 0
  const { api, trace } = mock((message, item) => {
    switch (message.type) {
      case 'probe': return 'match'
      case 'claim': return 'hold'
      case 'offer': return 'wait'
      case 'poll': return ++polls === 1 ? 'send' : 'run'
      case 'transfer': return 'wait'
      case 'update': {
        updates += 1
        if (updates === 1) return 'pause'
        if (updates === 2) return 'run'
        item.state = 'complete'
        item.bytesReceived = item.fileSize = item.totalBytes
        return 'done'
      }
      default: return 'leave'
    }
  })
  await follow(api, task.id, async () => {})
  const steps = trace.map((event) => event.type ?? event)
  assert.ok(steps.indexOf('transfer') < steps.indexOf('resume'))
  assert.deepEqual(steps.filter((step) => step === 'pause' || step === 'resume'),
    ['pause', 'resume', 'pause', 'resume'])
})

test('a v2 run never resumes a download the user paused in the browser', async () => {
  let polls = 0
  let updates = 0
  const { api, trace } = mock((message, item) => {
    switch (message.type) {
      case 'probe': return 'match'
      case 'claim': return 'hold'
      case 'offer': return 'wait'
      case 'poll': return ++polls === 1 ? 'send' : 'run'
      case 'transfer': return 'wait'
      case 'update': {
        updates += 1
        if (updates === 1) {
          item.paused = true
          return 'pause'
        }
        if (updates === 2) return 'run'
        item.state = 'interrupted'
        return 'done'
      }
      default: return 'leave'
    }
  })
  await follow(api, task.id, async () => {})
  assert.equal(trace.filter((step) => step === 'resume').length, 1)
  assert.equal(trace.filter((step) => step === 'pause').length, 1)
  assert.ok(trace.find(({ type }) => type === 'transfer'))
})

test('the transfer still goes out without a cookies API or when cookies fail', async () => {
  for (const broken of ['missing', 'throws']) {
    let polls = 0
    const { api, trace } = mock(({ type }) => {
      switch (type) {
        case 'probe': return 'match'
        case 'claim': return 'hold'
        case 'offer': return 'wait'
        case 'poll': return ++polls === 1 ? 'send' : 'release'
        case 'transfer': return 'wait'
        default: return 'leave'
      }
    })
    if (broken === 'missing') delete api.cookies
    else api.cookies = { getAll: async () => { throw new Error('denied') } }
    await follow(api, task.id, async () => {})
    assert.equal(trace.find(({ type }) => type === 'transfer').cookie, '')
    assert.ok(trace.includes('erase'))
  }
})

test('a download Stow is not asking about keeps the browser file name step', () => {
  assert.equal(holdFilename({ id: 999, filename: 'other.zip' }, () => assert.fail('suggest is the browser default')), false)
})

test('a takeover keeps the browser Save As step closed until the browser copy is cancelled', async () => {
  let polls = 0
  const { api, trace } = mock(({ type }) => {
    if (type === 'poll') return ++polls === 1 ? 'send' : 'release'
    return { probe: 'match', claim: 'hold', offer: 'wait', transfer: 'wait' }[type] ?? 'leave'
  }, { filename: '' })
  const following = follow(api, task.id, async () => {})
  assert.equal(holdFilename({ id: task.id, filename: 'C:/Downloads/course.zip' }, () => trace.push('suggest')), true)
  await following
  const steps = trace.map((event) => event.type ?? event)
  assert.equal(trace.find(({ type }) => type === 'offer').filename, 'course.zip')
  assert.ok(steps.indexOf('erase') < steps.indexOf('suggest'))
  assert.equal(steps.filter((step) => step === 'suggest').length, 1)
})

test('keeping a download in the browser lets it ask where to save after the choice', async () => {
  const { api, trace } = mock(({ type }) => ({ probe: 'match', claim: 'hold', offer: 'wait', poll: 'leave' })[type])
  const following = follow(api, task.id, async () => {})
  assert.equal(holdFilename({ id: task.id, filename: 'course.zip' }, () => trace.push('suggest')), true)
  await following
  const steps = trace.map((event) => event.type ?? event)
  assert.ok(steps.lastIndexOf('poll') < steps.indexOf('suggest'))
  assert.ok(steps.indexOf('resume') < steps.indexOf('suggest'))
  assert.equal(holdFilename({ id: task.id, filename: 'course.zip' }, () => {}), false)
})

test('a tracked browser download chooses where to save before it is followed', async () => {
  const { api, trace } = mock(({ type }) => ({ probe: 'match', claim: 'hold', offer: 'wait', poll: 'run', update: 'done' })[type])
  const following = follow(api, task.id, async () => {})
  holdFilename({ id: task.id, filename: 'course.zip' }, () => trace.push('suggest'))
  await following
  const steps = trace.map((event) => event.type ?? event)
  assert.ok(steps.indexOf('suggest') < steps.indexOf('update'))
})

test('cancelling from Stow cancels before releasing the file name step', async () => {
  const { api, trace } = mock(({ type }) => ({ probe: 'match', claim: 'hold', offer: 'wait', poll: 'cancel', update: 'done' })[type])
  const following = follow(api, task.id, async () => {})
  holdFilename({ id: task.id, filename: 'course.zip' }, () => trace.push('suggest'))
  await following
  const steps = trace.map((event) => event.type ?? event)
  assert.ok(steps.indexOf('cancel') < steps.indexOf('suggest'))
})

test('a download Stow leaves at once is released without waiting', async () => {
  const { api, trace } = mock(() => 'leave')
  const following = follow(api, task.id, async () => {})
  holdFilename({ id: task.id, filename: 'course.zip' }, () => trace.push('suggest'))
  await following
  assert.deepEqual(trace, [{ type: 'probe' }, 'suggest', 'disconnect'])
})

test('only a download starting now is new; the history a browser replays at startup is not', () => {
  const now = Date.parse('2026-12-04T08:00:00.000Z')
  const fresh = { id: 1, state: 'in_progress', incognito: false, startTime: '2026-12-04T07:59:58.000Z' }
  assert.equal(isNewDownload(fresh, now), true)
  for (const old of [
    { ...fresh, state: 'complete' },
    { ...fresh, state: 'interrupted' },
    // An interrupted download the browser resumes by itself at startup.
    { ...fresh, startTime: '2026-12-03T21:15:00.000Z' },
    { ...fresh, startTime: undefined },
    { ...fresh, incognito: true },
    { ...fresh, byExtensionId: 'another-extension' },
    undefined,
  ]) {
    assert.equal(isNewDownload(old, now), false, JSON.stringify(old))
  }
})

test('a browser starting with a long download history never starts Stow', async () => {
  const listeners = {}
  const event = (name) => ({ addListener: (callback) => { listeners[name] = callback } })
  let launches = 0
  globalThis.chrome = {
    downloads: { onCreated: event('created'), onDeterminingFilename: event('filename'), search: async () => [] },
    runtime: {
      onInstalled: event('installed'),
      connectNative() {
        launches += 1
        return {
          onMessage: { addListener() {} },
          onDisconnect: { addListener: (callback) => callback() },
          postMessage() {},
          disconnect() {},
        }
      },
    },
    contextMenus: { onClicked: event('menu'), create() {} },
  }
  try {
    await import('../browser-extension/worker.js')
    const day = Date.now() - 24 * 60 * 60 * 1000
    for (let id = 1; id <= 500; id += 1) {
      listeners.created({
        id, incognito: false, danger: 'safe', mime: 'application/zip',
        state: ['complete', 'interrupted', 'in_progress'][id % 3],
        startTime: new Date(day + id * 1000).toISOString(),
        url: `https://example.com/${id}.zip`,
      })
    }
    await new Promise((resolve) => globalThis.setTimeout(resolve, 0))
    assert.equal(launches, 0)
    listeners.created({ id: 501, incognito: false, state: 'in_progress', startTime: new Date().toISOString() })
    await new Promise((resolve) => globalThis.setTimeout(resolve, 0))
    assert.equal(launches, 1)
  } finally {
    delete globalThis.chrome
  }
})

test('the companion asks Stow about a few downloads at a time and each one once', async () => {
  let launches = 0
  let open
  const gate = new Promise((resolve) => { open = resolve })
  const api = {
    runtime: {
      connectNative() {
        launches += 1
        let receive
        return {
          onMessage: { addListener: (callback) => { receive = callback } },
          onDisconnect: { addListener() {} },
          postMessage: ({ type }) => receive({ probe: 'match', claim: 'hold', offer: 'wait' }[type] ?? 'leave'),
          disconnect() {},
        }
      },
    },
    downloads: {
      search: async ({ id }) => [{ ...task, id, state: 'complete' }],
      pause: async () => {},
      resume: async () => {},
    },
  }
  // Every offer waits for an answer in Stow until the gate opens.
  const waiting = Array.from({ length: 8 }, (_, index) => follow(api, 100 + index, () => gate))
  await new Promise((resolve) => globalThis.setTimeout(resolve, 0))
  assert.equal(launches, 8)
  await follow(api, 100, () => gate)
  await follow(api, 200, () => gate)
  assert.equal(launches, 8)
  open()
  await Promise.all(waiting)
  await follow(api, 200, async () => {})
  assert.equal(launches, 9)
})
