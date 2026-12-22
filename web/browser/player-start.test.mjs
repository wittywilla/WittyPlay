// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Joining a game in the player (PLAY-651), and what the player view does to start a standalone emulator (PLAY-615, 626).
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { routes } from './fixtures/game.mjs'

// ---- the player view: joining, and starting an emulator ----

const player = (params, more = {}) => ({ view: 'player', params: { item: '301', ...params }, routes: routes(more) })
// What the server answers for a seat's session that has ended by the time it is asked for: nothing to stream.
const ENDED = problem(404, 'PLAY404', 'This game has ended.')
const PLAYER_ROUTES = { listGameControllers: { layouts: {}, pads: [] }, getGamePictures: {} }

scenario('accepting an invite takes a seat and then asks for that game, not a new one', player({ invite: 'abc' }, { ...PLAYER_ROUTES, acceptOnlineInvite: { sid: 's-1', seat: 1, itemId: 301, title: 'Test game 1', console: 'nes', host: 'Sam', yours: false, route: '/game/301?join=s-1' }, getPlay: ENDED }), async (page) => {
  assert.deepEqual((await page.called('acceptOnlineInvite')).path, { id: 'abc' })
  const call = await page.called('getPlay')
  assert.deepEqual([call.path, call.query], [{ sid: 's-1' }, { client: 'browser' }])
  await page.see('This game has ended.')
  assert.equal(page.calls.filter((c) => c.op === 'playGame' || c.op === 'prepareGame').length, 0)
  page.session.errors.length = 0
})

scenario('joining a seat asks for that game without accepting anything', player({ join: 's-2' }, { ...PLAYER_ROUTES, getPlay: ENDED }), async (page) => {
  assert.deepEqual((await page.called('getPlay')).path, { sid: 's-2' })
  await page.see('This game has ended.')
  assert.equal(page.calls.filter((c) => ['acceptOnlineInvite', 'playGame'].includes(c.op)).length, 0)
  page.session.errors.length = 0
})

const emulator = (more) => player({ emulator: 'test_emu' }, more)

scenario('an emulator that refuses says why, and Back returns to the game', emulator({ playGameEmulator: problem(409, 'PLAY409', 'It needs firmware of your own.') }), async (page) => {
  await page.see('Test game 1 didn’t start')
  await page.see('It needs firmware of your own.')
  assert.deepEqual((await page.called('playGameEmulator')).body, { emulator: 'test_emu' })
  await page.none('button', 'Try again')
  await page.click('button', 'Back')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'detail', params: { item: '301' } })
  page.session.errors.length = 0
})

scenario('a busy server offers Try again, which starts it once more', emulator({ playGameEmulator: problem(503, 'PLAY503', 'The server is busy.') }), async (page) => {
  await page.see('The server is busy.')
  await page.click('button', 'Try again')
  await page.called('playGameEmulator', { nth: 1 })
  await page.see('The server is busy.')
  page.session.errors.length = 0
})

let answer = null
const at = '/api/v2/modules/wittyplay/docker/sessions/e-1'
const SESSION = { id: 'e-1', backend: 'docker+webrtc', emulator: 'test_emu', name: 'Test emulator', stop: at, pause: `${at}/pause`, resume: `${at}/resume`, connect: `${at}/connect`, width: 640, height: 480, fps: 60, players: 1, notices: [] }
scenario('Cancel while it starts goes back to the game, and the game that then arrives is stopped', () => {
  answer = null
  return emulator({ playGameEmulator: () => new Promise((ok) => { answer = ok }), stopDockerSession: {} })
}, async (page) => {
  await page.see('Starting Test game 1…')
  await page.called('playGameEmulator')
  await page.click('button', 'Cancel')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'detail', params: { item: '301' } })
  // The host takes the person away, which is what ends this view's page; here the game arrives late instead.
  answer(SESSION)
  assert.deepEqual((await page.called('stopDockerSession')).path, { sid: 'e-1' })
})
