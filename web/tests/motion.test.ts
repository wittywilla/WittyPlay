// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { motionMessage, turned } from '../motion'

test('a motion message carries the server’s units', () => {
  const m = motionMessage(1, [9.80665, 0, -9.80665], [10, -10, 100000])
  const v = new DataView(m.buffer)
  assert.equal(m.length, 14)
  assert.deepEqual([m[0], m[1]], [0xe1, 1])
  assert.deepEqual([2, 4, 6, 8, 10, 12].map((at) => v.getInt16(at, true)), [4096, 0, -4096, 160, -160, 32767])
})

test('readings turn with the screen', () => {
  const round = (a: number[]) => a.map((n) => Math.round(n) + 0)
  assert.deepEqual(round(turned([1, 2, 3], 0)), [1, 2, 3])
  // Turned a quarter anticlockwise, the device's top is to the player's left.
  assert.deepEqual(round(turned([0, 1, 0], 90)), [-1, 0, 0])
})
