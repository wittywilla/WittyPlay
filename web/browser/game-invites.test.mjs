// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Playing together and moving a game here (PLAY-651): invites in WittyPlay's status bar, joining one in the player, a game
// running on another device; and what the player view does to start a standalone emulator (PLAY-615, 626).
import assert from 'node:assert/strict'
import { problem, scenario as raw } from './driver.mjs'
import { routes, scenario } from './fixtures/game.mjs'

const hour = 1_790_000_000
const invite = (id, fromName, more = {}) => ({ id, from: 2, fromName, to: 1, sid: 's-' + id, itemId: 301, title: 'Test game 1', console: 'nes', sentAt: hour, expiresAt: hour + 600, ...more })
const library = (more = {}, o = {}) => ({ view: 'games', routes: routes(more), ...o })
const invites = (...received) => ({ received, sent: [] })

// ---- invites in the status bar ----

scenario('an invite is said once, shown in the status bar and opens Together', library({ listOnlineInvites: invites(invite('a1', 'Sam')) }), async (page) => {
  await page.see('Sam invites you to play Test game 1')
  await page.click('link', '1 invite from Sam')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'wittyplay-online', params: { tab: 'together' } })
})

scenario('“See invites” on the message opens Together too', library({ listOnlineInvites: invites(invite('a1', 'Sam')) }), async (page) => {
  await page.click('button', 'See invites')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'wittyplay-online', params: { tab: 'together' } })
})

scenario('two invites are counted', library({ listOnlineInvites: invites(invite('a1', 'Sam'), invite('a2', 'Kit')) }), async (page) => {
  await page.find('link', '2 invites')
  await page.see('Sam invites you to play Test game 1')
  await page.see('Kit invites you to play Test game 1')
})

// The page asks every twenty seconds; here that is a second and a half.
const SOON = `{ const real = window.setInterval; window.setInterval = (f, ms, ...a) => real(f, ms === 20000 ? 1500 : ms, ...a) }`
let gone = false
scenario('an invite that has run out or was cancelled leaves the status bar', () => {
  gone = false
  return library({ listOnlineInvites: () => (gone ? invites() : invites(invite('a1', 'Sam'))) }, { init: SOON })
}, async (page) => {
  await page.find('link', '1 invite from Sam')
  gone = true
  await page.none('link', '1 invite from Sam')
})

scenario('a guest is not asked about invites', library({}, { hello: { person: { name: 'Guest', admin: false, kind: 'guest' } } }), async (page) => {
  await page.see('Test game 1')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'listOnlineInvites').length, 0)
})

// ---- continue here: a game of this person's running on another device ----

const PLAYING = { id: 's9', itemId: 301, title: 'Test game 1', console: 'nes', device: 'Living room', startedAt: hour, seats: [] }

scenario('a game running elsewhere offers Continue here, which opens it where it was', library({ listGamesPlaying: PLAYING }, { params: { library: '7' } }), async (page) => {
  await page.find('region', 'Test game 1 is playing on Living room')
  await page.click('link', 'Continue here')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player', params: { resume: '1', item: '301' } })
})

scenario('with nothing running there is no Continue here', library({}, { params: { library: '7' } }), async (page) => {
  await page.called('listGamesPlaying')
  await page.see('Test game 1')
  await page.none('link', 'Continue here')
})

// ---- the player view: joining, and starting an emulator ----

const player = (params, more = {}) => ({ view: 'player', params: { item: '301', ...params }, routes: routes(more) })
// What the server answers for a seat's session that has ended by the time it is asked for: nothing to stream.
const ENDED = problem(404, 'PLAY404', 'This game has ended.')
const PLAYER_ROUTES = { listGameControllers: { layouts: {}, pads: [] }, getGamePictures: {} }

raw('accepting an invite takes a seat and then asks for that game, not a new one', player({ invite: 'abc' }, { ...PLAYER_ROUTES, acceptOnlineInvite: { sid: 's-1', seat: 1, itemId: 301, title: 'Test game 1', console: 'nes', host: 'Sam', yours: false, route: '/game/301?join=s-1' }, getPlay: ENDED }), async (page) => {
  assert.deepEqual((await page.called('acceptOnlineInvite')).path, { id: 'abc' })
  const call = await page.called('getPlay')
  assert.deepEqual([call.path, call.query], [{ sid: 's-1' }, { client: 'browser' }])
  await page.see('This game has ended.')
  assert.equal(page.calls.filter((c) => c.op === 'playGame' || c.op === 'prepareGame').length, 0)
  page.session.errors.length = 0
})

raw('joining a seat asks for that game without accepting anything', player({ join: 's-2' }, { ...PLAYER_ROUTES, getPlay: ENDED }), async (page) => {
  assert.deepEqual((await page.called('getPlay')).path, { sid: 's-2' })
  await page.see('This game has ended.')
  assert.equal(page.calls.filter((c) => ['acceptOnlineInvite', 'playGame'].includes(c.op)).length, 0)
  page.session.errors.length = 0
})

const emulator = (more) => player({ emulator: 'test_emu' }, more)

raw('an emulator that refuses says why, and Back returns to the game', emulator({ playGameEmulator: problem(409, 'PLAY409', 'It needs firmware of your own.') }), async (page) => {
  await page.see('Test game 1 didn’t start')
  await page.see('It needs firmware of your own.')
  assert.deepEqual((await page.called('playGameEmulator')).body, { emulator: 'test_emu' })
  await page.none('button', 'Try again')
  await page.click('button', 'Back')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'detail', params: { item: '301' } })
  page.session.errors.length = 0
})

raw('a busy server offers Try again, which starts it once more', emulator({ playGameEmulator: problem(503, 'PLAY503', 'The server is busy.') }), async (page) => {
  await page.see('The server is busy.')
  await page.click('button', 'Try again')
  await page.called('playGameEmulator', { nth: 1 })
  await page.see('The server is busy.')
  page.session.errors.length = 0
})

let answer = null
const at = '/api/v2/modules/wittyplay/docker/sessions/e-1'
const SESSION = { id: 'e-1', backend: 'docker+webrtc', emulator: 'test_emu', name: 'Test emulator', stop: at, pause: `${at}/pause`, resume: `${at}/resume`, connect: `${at}/connect`, width: 640, height: 480, fps: 60, players: 1, notices: [] }
raw('Cancel while it starts goes back to the game, and the game that then arrives is stopped', () => {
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
