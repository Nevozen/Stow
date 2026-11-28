import assert from 'node:assert/strict'
import { test } from 'node:test'
import { changeSelection } from '../src/lib/selection.ts'

test('select and clear visible links without changing selections outside the search', () => {
  const selected = new Set(['hidden', 'visible-a'])
  const visible = ['visible-a', 'visible-b']
  assert.deepEqual(changeSelection(selected, visible, true), new Set(['hidden', 'visible-a', 'visible-b']))
  assert.deepEqual(changeSelection(selected, visible, false), new Set(['hidden']))
  assert.deepEqual(selected, new Set(['hidden', 'visible-a']))
})
