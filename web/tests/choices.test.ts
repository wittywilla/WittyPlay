// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The person's choices over the host's storage (app/host/ui/userPrefs.ts).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { forDevice, getUserPref, openChoices, refreshChoices, setUserPref, type ChoiceStore } from '../app/host/ui/userPrefs.ts'

const store = () => {
  const kept = new Map<string, unknown>()
  const writes: [string, unknown][] = []
  let refuse = false
  const s: ChoiceStore = {
    get: async (k) => kept.get(k),
    set: async (k, v) => { if (refuse) throw new Error('full'); writes.push([k, v]); kept.set(k, v) },
    remove: async (k) => { writes.push([k, undefined]); kept.delete(k) },
    keys: async () => [...kept.keys()],
  }
  return { s, kept, writes, full: () => { refuse = true } }
}

test('choices are read from the host, written as they are made, and read again after another view changed them', async () => {
  const { s, kept, writes } = store()
  kept.set('layout', 'list')
  await openChoices(s, 'phone')
  assert.equal(getUserPref('layout', 'grid'), 'list')
  await setUserPref('layout', 'grid')
  await setUserPref('layout', 'grid')
  assert.deepEqual(writes, [['layout', 'grid']])
  // Many changes while one is on its way are one more write, of the last.
  void setUserPref('size', 1)
  void setUserPref('size', 2)
  await setUserPref('size', 3)
  assert.deepEqual(writes.slice(1), [['size', 1], ['size', 3]])
  await setUserPref('size', null)
  assert.equal(kept.has('size'), false)
  kept.set('layout', 'dense')
  kept.set('tip', true)
  await refreshChoices()
  assert.equal(getUserPref('layout', 'grid'), 'dense')
  assert.equal(getUserPref('tip', false), true)
  assert.equal(forDevice('player.touch'), 'player.touch@phone')
})

test('a choice the host would not keep holds for this visit, and says so', async () => {
  const { s, full } = store()
  const why: string[] = []
  await openChoices(s, 'web', (e) => why.push((e as Error).message))
  full()
  await setUserPref('layout', 'list')
  assert.deepEqual(why, ['full'])
  assert.equal(getUserPref('layout', 'grid'), 'list')
})
