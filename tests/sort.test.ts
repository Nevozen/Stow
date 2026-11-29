import assert from 'node:assert/strict'
import { test } from 'node:test'
import { sortJobs } from '../src/lib/sort.ts'
import type { Job } from '../src/lib/transfers.ts'

function job(partial: Partial<Job>): Job {
  return {
    id: Math.random().toString(36).slice(2),
    itemId: null,
    label: 'file',
    host: 'example.test',
    filename: null,
    state: 'downloading',
    source: 'http',
    priority: 'normal',
    resumable: true,
    totalBytes: null,
    downloadedBytes: 0,
    speedBytes: null,
    createdAt: '2026-01-01T00:00:00Z',
    finishedAt: null,
    missing: false,
    stopping: null,
    canPause: true,
    canResume: false,
    canCancel: true,
    ...partial,
  } as Job
}

test('sortJobs orders by name, size, and priority', () => {
  const jobs = [
    job({ filename: 'b.zip', totalBytes: 10, priority: 'low' }),
    job({ filename: 'a.zip', totalBytes: 30, priority: 'high' }),
    job({ filename: 'c.zip', totalBytes: 20, priority: 'normal' }),
  ]
  assert.deepEqual(sortJobs(jobs, { key: 'name', direction: 'asc' }).map((j) => j.filename), ['a.zip', 'b.zip', 'c.zip'])
  assert.deepEqual(sortJobs(jobs, { key: 'size', direction: 'desc' }).map((j) => j.totalBytes), [30, 20, 10])
  assert.deepEqual(sortJobs(jobs, { key: 'priority', direction: 'desc' }).map((j) => j.priority), ['high', 'normal', 'low'])
  assert.deepEqual(sortJobs(jobs, { key: 'priority', direction: 'asc' }).map((j) => j.priority), ['low', 'normal', 'high'])
})

test('sortJobs orders by date added and progress', () => {
  const jobs = [
    job({ createdAt: '2026-01-03T00:00:00Z', totalBytes: 100, downloadedBytes: 50 }),
    job({ createdAt: '2026-01-01T00:00:00Z', totalBytes: 100, downloadedBytes: 10 }),
    job({ createdAt: '2026-01-02T00:00:00Z', totalBytes: 200, downloadedBytes: 100 }),
  ]
  assert.deepEqual(
    sortJobs(jobs, { key: 'added', direction: 'asc' }).map((j) => j.createdAt.slice(8, 10)),
    ['01', '02', '03'],
  )
  assert.deepEqual(
    sortJobs(jobs, { key: 'progress', direction: 'asc' }).map((j) => j.downloadedBytes),
    [10, 50, 100],
  )
})
