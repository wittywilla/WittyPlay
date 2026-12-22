// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What a game's page knows about the game (PLAY-648: pictures, ratings, credits and the administrator's match) and
// looking games up again (PLAY-647).
import assert from 'node:assert/strict'
import { DETAILS, routes, scenario, seen } from './fixtures/game.mjs'

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
const SHOTS = { ...DETAILS, art: [{ kind: 'screenshot', url: '/api/v2/modules/wittyplay/games/301/art/0' }] }
const play = (more = {}, o = {}) => seen({ view: 'games', params: { game: '301' }, routes: routes(more), ...o })
const item = (more = {}, o = {}) => seen({ view: 'games', params: { item: '301' }, routes: routes(more), ...o })
const open = async (page) => page.click('DisclosureTriangle', /files and advanced/i)

scenario('the page shows the game, its ratings for each board, its scores and who to credit', play(), async (page) => {
  await page.find('heading', 'Test game 1')
  for (const words of ['A made-up game about testing.', 'March 4, 1991', 'Test studio', 'Test publisher', 'Test series', '82/100', 'Critics · 12 votes', 'Test board 12', 'Other board T', 'Details from Test source (CC0).']) await page.see(words)
  await page.find('list', 'Age ratings')
})

scenario('a screenshot on the game page opens larger and closes', play({ getGameMetadata: SHOTS, getGameArt: { contentType: 'image/png', base64: PNG } }), async (page) => {
  await page.click('button', 'In the game: show larger')
  await page.find('dialog', /Test game 1|Screenshot/)
  await page.press('Escape')
  await page.none('dialog', /Test game 1|Screenshot/)
})

scenario('a screenshot on the item page opens larger and closes', item({ getGameMetadata: SHOTS, getGameArt: { contentType: 'image/png', base64: PNG } }), async (page) => {
  await page.click('button', 'Screenshot from Test game 1: open larger')
  await page.find('dialog', 'Screenshot')
  await page.click('button', 'Close', { within: ['dialog', 'Screenshot'] })
  await page.none('dialog', 'Screenshot')
})

// ---- the match ----

const RESULTS = { query: 'Test game 1', results: [{ source: 'libretro', id: 'abc', title: 'Test game 1 (World)', year: 1991, score: 97 }, { source: 'wikidata', id: 'Q1', title: 'Test game 1', score: 80 }], failed: [] }

scenario('Fix match searches, and the chosen game is matched and locked', play({ searchGameMetadata: ({ query }) => ({ ...RESULTS, query: query.q }), matchGameMetadata: { ...DETAILS, matchMethod: 'manual', locked: true } }), async (page) => {
  await open(page)
  await page.see('Matched by name, 90% sure (libretro database).')
  await page.click('button', 'Fix match')
  await page.find('dialog', 'Which game is this?')
  assert.deepEqual((await page.called('searchGameMetadata')).query, { q: 'Test game 1' })
  await page.see('1991 · libretro database · 97% alike')
  await page.type('textbox', "Game's name", 'Other name')
  await page.click('button', 'Search')
  assert.deepEqual((await page.called('searchGameMetadata', { nth: 1 })).query, { q: 'Other name' })
  // Search is off while it looks: Enter counts once the answer is in.
  await page.settled()
  await page.type('textbox', "Game's name", 'Third name')
  await page.press('Enter')
  assert.deepEqual((await page.called('searchGameMetadata', { nth: 2 })).query, { q: 'Third name' })
  await page.click('button', /Test game 1 \(World\)/)
  const call = await page.called('matchGameMetadata')
  assert.deepEqual([call.path, call.body], [{ id: '301' }, { source: 'libretro', id: 'abc', lock: true }])
  await page.none('dialog', 'Which game is this?')
  assert.match((await page.askedFor('notify')).text, /Match saved/)
})

scenario('a match can be chosen without locking it, and a source that did not answer is named', play({ searchGameMetadata: { ...RESULTS, failed: ['Test source'] }, matchGameMetadata: DETAILS }), async (page) => {
  await open(page)
  await page.click('button', 'Fix match')
  await page.see('Test source didn’t answer.')
  await page.click('checkbox', 'Lock this match, so it stays as chosen')
  await page.click('button', /Q1|80% alike/)
  assert.deepEqual((await page.called('matchGameMetadata')).body, { source: 'wikidata', id: 'Q1', lock: false })
})

scenario('“It has no match” removes the match', play({ searchGameMetadata: { ...RESULTS, results: [] }, unmatchGameMetadata: { ok: true } }), async (page) => {
  await open(page)
  await page.click('button', 'Fix match')
  await page.see('Nothing found.')
  await page.click('button', 'It has no match')
  assert.deepEqual((await page.called('unmatchGameMetadata')).path, { id: '301' })
  await page.none('dialog', 'Which game is this?')
  assert.match((await page.askedFor('notify')).text, /Match removed/)
})

scenario('Cancel and Escape close the match search without changing anything', play({ searchGameMetadata: RESULTS }), async (page) => {
  await open(page)
  await page.click('button', 'Fix match')
  await page.click('button', 'Cancel')
  await page.none('dialog', 'Which game is this?')
  await page.click('button', 'Fix match')
  await page.find('dialog', 'Which game is this?')
  await page.press('Escape')
  await page.none('dialog', 'Which game is this?')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'matchGameMetadata' || c.op === 'unmatchGameMetadata').length, 0)
})

scenario('Lock and Unlock send whether to lock', play({ getGameMetadata: ({ n }) => ({ ...DETAILS, locked: n === 2 }), matchGameMetadata: ({ body }) => ({ ...DETAILS, locked: body.lock }) }), async (page) => {
  await open(page)
  await page.click('button', 'Lock')
  assert.deepEqual((await page.called('matchGameMetadata')).body, { lock: true })
  await page.see('(libretro database), locked.')
  await page.click('button', 'Unlock')
  assert.deepEqual((await page.called('matchGameMetadata', { nth: 1 })).body, { lock: false })
  await page.find('button', 'Lock')
})

scenario('a game with no match offers to find one', play({ getGameMetadata: { ...DETAILS, matchSource: '', matchMethod: '', confidence: 0 } }), async (page) => {
  await open(page)
  await page.see('No match found.')
  await page.find('button', 'Find a match')
  await page.none('button', 'Lock')
})

scenario('someone who is not an administrator sees no match controls', play({}, { admin: false }), async (page) => {
  await page.click('DisclosureTriangle', 'Files and advanced')
  await page.see('Import a battery save')
  await page.gone('Matched by name')
  await page.none('button', 'Fix match')
})

// ---- looking games up again (PLAY-647) ----

const IDLE = { games: 6, waiting: 0, later: 0, pictures: 0, running: false, native: 0, english: 0, logos: 0, since: 0 }
const RUNNING = { ...IDLE, waiting: 4, running: true, since: 1_790_000_000 }
const libraries = [
  ['WittyPlay’s library', { params: {} }],
  ['the item page’s library', { params: { library: '7' } }],
]

for (const [name, at] of libraries) {
  scenario(`in ${name}, Cancel does not refresh`, seen({ view: 'games', ...at, routes: routes({ getLibraryRefresh: IDLE }) }), async (page) => {
    await page.click('button', 'Refresh game details')
    await page.find('alertdialog', 'Refresh every game’s details?')
    await page.see('What people typed or chose stays.')
    await page.click('button', 'Cancel')
    await page.none('alertdialog', 'Refresh every game’s details?')
    await page.settled()
    assert.equal(page.calls.filter((c) => c.op === 'refreshLibraryDetails').length, 0)
  })

  let started = false
  scenario(`in ${name}, confirming refreshes the library and says how far it is`, () => {
    started = false
    return seen({ view: 'games', ...at, routes: routes({ getLibraryRefresh: () => (started ? RUNNING : IDLE), refreshLibraryDetails: () => { started = true; return { started: true, games: 6 } } }) })
  }, async (page) => {
    await page.click('button', 'Refresh game details')
    await page.click('button', 'Refresh game details', { within: ['alertdialog', 'Refresh every game’s details?'] })
    assert.deepEqual((await page.called('refreshLibraryDetails')).path, { id: '7' })
    assert.match((await page.askedFor('notify')).text, /Looking up 6 games again/)
    await page.see('Looking up 2 of 6')
  })
}

scenario('a library with no games known offers no refresh', seen({ view: 'games', routes: routes({ getLibraryRefresh: { ...IDLE, games: 0 } }) }), async (page) => {
  await page.called('getLibraryRefresh')
  await page.see('Test game 1')
  await page.none('button', 'Refresh game details')
})

scenario('the game page refreshes its one game', play({ refreshGameMetadata: { started: true } }), async (page) => {
  await open(page)
  await page.click('button', 'Refresh game details')
  assert.deepEqual((await page.called('refreshGameMetadata')).path, { id: '301' })
  assert.match((await page.askedFor('notify')).text, /Looking this game up again/)
})

