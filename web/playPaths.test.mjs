// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { backKeyDoes, isPlayTop, PLAY_HOME } from './app/shell/playPaths.ts'

// "Press Esc (or Backspace) on a keyboard", the tip says. Esc did nothing on the app's own Games address, which shows
// WittyPlay's top page, nor on any page further in.
test("the app's Games address is a top page, as WittyPlay Online's own is", () => {
  assert.equal(isPlayTop(PLAY_HOME), true)
  assert.equal(isPlayTop('/games'), true)
  assert.equal(isPlayTop('/wittyplay/consoles'), false)
  assert.equal(isPlayTop('/wittyplay/game/7'), false)
})

test('Esc puts WittyPlay away on a top page and steps back a page further in', () => {
  assert.equal(backKeyDoes(true, true, false), 'exit')
  assert.equal(backKeyDoes(true, false, false), 'exit', 'Backspace or a remote\'s Back on a top page')
  assert.equal(backKeyDoes(false, true, false), 'step-back', 'Esc on a console\'s page')
  assert.equal(backKeyDoes(false, false, false), 'nothing', 'Backspace further in is the app\'s own')
  assert.equal(backKeyDoes(false, true, true), 'nothing', 'Esc while typing leaves the box')
})
