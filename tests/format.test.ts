import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileKind, formatEta, formatSpeed } from '../src/lib/format.ts'

test('formatSpeed appends a per-second suffix', () => {
  assert.equal(formatSpeed(512), '512 B/s')
  assert.equal(formatSpeed(3 * 1024 * 1024), '3 MiB/s')
  assert.equal(formatSpeed(1024), '1 KiB/s')
})

test('formatEta chooses seconds, minutes, or hours and minutes', () => {
  assert.equal(formatEta(31), '31 s')
  assert.equal(formatEta(59.6), '1 min')
  assert.equal(formatEta(61), '1 min')
  assert.equal(formatEta(754), '12 min')
  assert.equal(formatEta(3600), '1 h 0 min')
  assert.equal(formatEta(3665), '1 h 1 min')
})

test('fileKind groups common extensions and falls back to other', () => {
  assert.equal(fileKind('archive.tar.gz'), 'archive')
  assert.equal(fileKind('movie.MP4'), 'video')
  assert.equal(fileKind('song.flac'), 'audio')
  assert.equal(fileKind('photo.heic'), 'image')
  assert.equal(fileKind('report.pdf'), 'document')
  assert.equal(fileKind('setup.msi'), 'program')
  assert.equal(fileKind('no-extension'), 'other')
  assert.equal(fileKind('data.unknownext'), 'other')
  assert.equal(fileKind(''), 'other')
})
