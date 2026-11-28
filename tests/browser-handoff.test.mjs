import assert from 'node:assert/strict'
import { test } from 'node:test'
import { connectionStatus, follow } from '../browser-extension/handoff.js'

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
    ['ready', 'ready'], ['watching', 'watching'], ['busy', 'busy'], ['leave', 'unavailable'],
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
