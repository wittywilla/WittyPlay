// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { startOf, startQuery } from './app/playStart.ts'

test('the player view starts from the hello params: the game, and how to start it', () => {
  assert.equal(startOf(undefined), null)
  assert.equal(startOf({}), null)
  assert.equal(startOf({ item: 0 }), null)
  assert.equal(startOf({ item: 'abc' }), null)
  assert.deepEqual(startOf({ item: '12' }), { item: 12 })
  assert.deepEqual(startOf({ item: 12, resume: true, slot: 3, safe: '1', emulator: 'mame', join: 'abc_1', invite: 'x' }), { item: 12, resume: true, slot: 3, safe: true, emulator: 'mame', join: 'abc_1', invite: 'x' })
  // A word with a slash or a space is no id: it is dropped, not passed on into an address.
  assert.deepEqual(startOf({ item: 1, emulator: '../x', join: 'a b', slot: -2 }), { item: 1 })
  assert.equal(startQuery({ item: 4, resume: true, slot: 2 }).toString(), 'resume=1&slot=2')
  assert.equal(startQuery({ item: 4 }).toString(), '')
})
