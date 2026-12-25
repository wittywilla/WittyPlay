// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Save states' names and leaving a game without saving, the rules with no browser in them.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { cleanSaveName, defaultSaveName, MAX_SAVE_NAME, replaceQuestion, saveNameFits, saveTitle, slotName, stopPath } from './saves.ts'

test('a new save is named for the date and time, in the person’s own way of writing them', () => {
  const at = new Date(2026, 11, 5, 14, 32)
  assert.equal(defaultSaveName(at, 'en-GB'), '5 Dec 2026, 14:32')
  assert.equal(defaultSaveName(at, 'en-US'), 'Dec 5, 2026, 2:32 PM')
  assert.ok(saveNameFits(defaultSaveName(at, 'de')))
})

test('a save is called by its name, else by its slot', () => {
  assert.equal(saveTitle({ slot: 3, name: 'Before the boss' }), 'Before the boss')
  assert.equal(saveTitle({ slot: 3 }), 'Slot 3')
  assert.equal(saveTitle({ slot: 3, name: '' }), 'Slot 3')
  assert.equal(saveTitle({ slot: 0 }), 'Automatic')
  assert.equal(slotName(100), 'Before the last load')
  assert.equal(slotName(103), 'Before starting over')
  assert.equal(slotName(200), 'Earlier in-game save')
  assert.equal(replaceQuestion({ slot: 2, name: 'Castle' }), 'Replace “Castle”?')
  assert.equal(replaceQuestion({ slot: 2 }), 'Replace “Slot 2”?')
})

test('names are cleaned and limited as the server does', () => {
  assert.equal(cleanSaveName('  two\tlines\nhere  '), 'two lines here')
  assert.equal(cleanSaveName('bell\u0007 and  spaces'), 'bell and spaces')
  assert.ok(saveNameFits('é'.repeat(MAX_SAVE_NAME)), 'counted in characters, not bytes')
  assert.ok(!saveNameFits('x'.repeat(MAX_SAVE_NAME + 1)))
  assert.equal(MAX_SAVE_NAME, 80)
})

test('Quit without saving asks the server not to write the resume state; Save and quit does', () => {
  assert.equal(stopPath('abc', true), '/modules/wittyplay/play/abc')
  assert.equal(stopPath('abc', false), '/modules/wittyplay/play/abc?save=false')
  assert.equal(stopPath('a/b', false), '/modules/wittyplay/play/a%2Fb?save=false')
})

test('a rename goes to the server as a PATCH, and every method as itself', async () => {
  const { requestVia } = await import('./app/pages/games/hostRequest.ts')
  const sent = []
  const as = (m) => (path, body) => { sent.push([m, path, body]); return Promise.resolve(m) }
  const send = requestVia({ get: as('GET'), del: as('DELETE'), put: as('PUT'), patch: as('PATCH'), post: as('POST') })
  for (const m of ['GET', 'DELETE', 'PUT', 'PATCH', 'POST']) assert.equal(await send(m, '/x', m === 'GET' || m === 'DELETE' ? undefined : { name: 'n' }), m)
  assert.deepEqual(sent[3], ['PATCH', '/x', { name: 'n' }])
  await assert.rejects(send('OPTIONS', '/x'))
})
