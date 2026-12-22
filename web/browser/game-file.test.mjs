// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game's files (PLAY-616): fixing what the game is, its other versions and discs, and the .wittyplay file page.
import assert from 'node:assert/strict'
import { problem } from './driver.mjs'
import { CONSOLES } from './fixtures/common.mjs'
import { ITEM, routes, scenario } from './fixtures/game.mjs'

const play = (more = {}, o = {}) => ({ view: 'games', params: { game: '301' }, routes: routes(more), ...o })
const advanced = (page) => page.click('DisclosureTriangle', /files and advanced/i)

const VERSIONS = { versions: [{ id: 301, label: 'Region one', current: true }, { id: 302, label: 'Revision 1' }], discs: [{ disc: 1, name: 'Disc 1' }, { disc: 2, name: 'Disc 2' }] }
const DETECTED = { detectedBy: 'folder', detectSure: 60, detectWhy: 'It was in a folder of that name.' }
const fix = (more = {}) => play({ listGameVersions: VERSIONS, getGameMetadata: ({ n }) => ({ ...more.meta, itemId: 301, status: 'done', locked: false, matchSource: '', matchMethod: '', confidence: 0, tags: '', released: '', developer: '', publisher: '', franchise: '', players: 0, scores: [], ages: [], art: [], credits: [], ...DETECTED }), ...more.routes })

// ---- Fix this game ----

scenario('the page says which file the game is, and its discs', fix(), async (page) => {
  await advanced(page)
  for (const words of ['2 MB', '/made-up/Test game 1.rom', 'Going by the folder it’s in, 60% sure.', '2 discs.', 'Disc 1, Disc 2']) await page.see(words)
})

scenario('another version can be opened', fix({ routes: { getGame: ({ path }) => (path.id === '302' ? { ...ITEM, id: 302, title: 'Test game 2' } : ITEM) } }), async (page) => {
  await advanced(page)
  await page.click('link', /^Revision 1/)
  await page.find('heading', 'Test game 2')
  await page.called('getGame', { where: (c) => c.path.id === '302' })
})

scenario('a version can be made a game of its own', fix({ routes: { splitGame: { ok: true } } }), async (page) => {
  await advanced(page)
  await page.click('button', 'Make Revision 1 a game of its own')
  assert.deepEqual((await page.called('splitGame')).path, { id: '302' })
  assert.match((await page.askedFor('notify')).text, /game of its own now/)
})

scenario('a game on the wrong console is moved to the right one', fix({ routes: { putGameConsole: ({ body }) => ({ console: body.console }) } }), async (page) => {
  await advanced(page)
  await page.click('button', 'Wrong console')
  await page.find('group', 'Which console this game is for')
  await page.click('button', CONSOLES[1].name)
  const call = await page.called('putGameConsole')
  assert.deepEqual([call.path, call.body], [{ id: '301' }, { console: 'gb' }])
  assert.match((await page.askedFor('notify')).text, /It’s a Test console B game now/)
})

scenario('Escape closes the console picker without moving anything', fix(), async (page) => {
  await advanced(page)
  await page.click('button', 'Wrong console')
  await page.find('group', 'Which console this game is for')
  await page.press('Escape')
  await page.none('group', 'Which console this game is for')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'putGameConsole').length, 0)
})

scenario('“It isn’t a game” leaves it out of the library', fix({ routes: { markNotAGame: { ok: true } } }), async (page) => {
  await advanced(page)
  await page.click('button', 'It isn’t a game')
  assert.deepEqual((await page.called('markNotAGame')).path, { id: '301' })
  assert.match((await page.askedFor('notify')).text, /won’t be listed/)
})

scenario('a refused fix says why and changes nothing', fix({ routes: { splitGame: problem(409, 'PLAY409', 'The library is being scanned.') } }), async (page) => {
  await advanced(page)
  await page.click('button', 'Make Revision 1 a game of its own')
  assert.equal((await page.askedFor('notify')).text, 'The library is being scanned.')
  // The refusal is what the test made happen.
  page.session.errors.length = 0
})

scenario('someone who is not an administrator gets the other versions and no fixing', play({ listGameVersions: VERSIONS, getGame: ({ path }) => (path.id === '302' ? { ...ITEM, id: 302, title: 'Test game 2' } : ITEM) }, { admin: false, params: { item: '301' } }), async (page) => {
  await page.find('region', 'Other versions of this game')
  await page.none('region', 'Fix this game')
  await page.click('link', /^Revision 1/)
  await page.find('heading', 'Test game 2')
})

// ---- the .wittyplay file ----

const LIMITS = { maxFile: 1e7, maxImage: 1e6, artworkRoles: ['boxfront', 'logo'], maxPerRole: 3, targets: ['a', 'b'], hotkeyActions: ['menu', 'saveState'], devices: ['gamepad'] }
const DOC = { wittyplay: 2, game: { details: { title: 'Test game 1', year: 1990, genres: ['Puzzle'] }, cheats: [{ label: 'Lives', code: 'AAAA', enabled: true }] } }
const FILE = { exists: true, name: 'Test game 1.wittyplay', verdict: 'same', console: 'nes', doc: DOC, pictures: {}, limits: LIMITS, version: 2 }
const SAVED = { saved: 'Test game 1.wittyplay', size: 100, verdict: 'same' }

const file = (more = {}, o = {}) => ({ view: 'games', params: { path: '/wittyplay/game/301/file' }, routes: routes({ getGameSidecar: FILE, putGameSidecar: SAVED, ...more }), ...o })

scenario('the game page’s .wittyplay link opens the file', play({ getGameSidecar: FILE }), async (page) => {
  await advanced(page)
  await page.click('link', 'Edit its .wittyplay file…')
  await page.find('heading', 'Test game 1.wittyplay')
  await page.see('Saved beside the game.')
  await page.see('Made for this very file.')
})

scenario('a game without one shows a draft, with no write-out', file({ getGameSidecar: { ...FILE, exists: false, draft: true, verdict: '' } }), async (page) => {
  await page.see('Not saved yet')
  await page.none('button', 'Write out to standard files')
})

scenario('only an administrator can edit it', file({}, { admin: false }), async (page) => {
  await page.see('Only an administrator can edit a game’s .wittyplay file.')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'getGameSidecar').length, 0)
})

scenario('what is changed is saved as the document', file(), async (page) => {
  await page.type('textbox', 'Title', 'New name')
  await page.type('textbox', 'Year', '1993')
  await page.type('textbox', 'Genres (commas between)', 'Puzzle, Action')
  await page.type('textbox', 'Core', 'test_core')
  await page.choose('Video', 'PAL (50 Hz)')
  await page.type('textbox', 'Gamepad for a', 'button:0')
  await page.click('checkbox', 'Turbo on b')
  await page.click('button', 'Set', { nth: 0 })
  await page.press('z')
  await page.type('textbox', 'Gamepad for Save state', 'button:8+button:5')
  await page.click('button', 'Add a cheat')
  await page.type('textbox', 'Name', 'Energy', { nth: 1 })
  await page.type('textbox', 'Code', 'BBBB', { nth: 1 })
  await page.choose('How it saves', 'On the cartridge')
  await page.click('button', 'Save')
  const call = await page.called('putGameSidecar')
  assert.deepEqual(call.path, { id: '301' })
  const { doc, add, screenshots } = call.body
  assert.deepEqual([add, screenshots], [{}, []])
  assert.deepEqual(doc.game.details, { title: 'New name', year: 1993, genres: ['Puzzle', 'Action'] })
  assert.deepEqual(doc.game.play, { core: 'test_core', videoStandard: 'pal' })
  assert.deepEqual(doc.game.saves, { kind: 'battery' })
  assert.deepEqual(doc.game.cheats, [{ label: 'Lives', code: 'AAAA', enabled: true }, { label: 'Energy', code: 'BBBB' }])
  assert.deepEqual(doc.controls.default.players, [{ player: 1, gamepad: { a: 'button:0' }, turbo: ['b'], keyboard: { a: 'KeyZ' } }])
  assert.deepEqual(doc.controls.default.hotkeys.actions, { saveState: { gamepad: 'button:8+button:5' } })
  assert.match((await page.askedFor('notify')).text, /Saved Test game 1\.wittyplay/)
  await page.called('getGameSidecar', { nth: 1 })
})

scenario('a second player’s controls are kept apart from the first’s', file(), async (page) => {
  await page.click('tab', 'Player 2')
  await page.type('textbox', 'Gamepad for a', 'button:1')
  await page.choose('Plugged in', 'gamepad')
  await page.click('button', 'Save')
  assert.deepEqual((await page.called('putGameSidecar')).body.doc.controls.default.players, [{ player: 2, gamepad: { a: 'button:1' }, device: 'gamepad' }])
})

scenario('pictures can be added, put first and removed', file({
  getGameSidecar: { ...FILE, doc: { ...DOC, game: { ...DOC.game, artwork: { boxfront: ['one.png', 'two.png'] } } }, pictures: {} },
}), async (page) => {
  await page.chooseFile('input[aria-label="Add a Logo"]', 'logo.png', 'made-up picture', 'image/png')
  await page.find('image', 'New Logo')
  await page.click('button', 'Show first')
  await page.click('button', 'Remove Box front 2')
  await page.click('button', 'Save')
  const { doc, add } = (await page.called('putGameSidecar')).body
  assert.equal(doc.game.artwork.boxfront, 'two.png')
  assert.equal(add.logo.length, 1)
  assert.match(add.logo[0], /^data:image\/png;base64,/)
})

scenario('the pictures a saved file holds are shown', file({
  getGameSidecar: { ...FILE, doc: { ...DOC, game: { ...DOC.game, artwork: { boxfront: 'one.png' } } }, pictures: { 'one.png': '/api/v2/modules/wittyplay/games/301/wittyplay/picture?name=one.png' } },
  getGameSidecarPicture: { contentType: 'image/png', base64: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==' },
}), async (page) => {
  await page.find('image', 'Box front, shown first')
  assert.deepEqual((await page.called('getGameSidecarPicture')).query, { name: 'one.png' })
})

scenario('a refused save says why', file({ putGameSidecar: problem(400, 'PLAY400', 'The year must be a number.') }), async (page) => {
  await page.click('button', 'Save')
  await page.see('One thing to fix')
  await page.see('The year must be a number.')
  assert.equal((await page.askedFor('notify')).text, 'Not saved: The year must be a number.')
  page.session.errors.length = 0
})

scenario('Download to share saves the file on this device', file({ downloadGameSidecar: { contentType: 'application/json', base64: Buffer.from('{"wittyplay":2}').toString('base64') } }), async (page) => {
  await page.click('button', 'Download to share')
  await page.called('downloadGameSidecar')
  const file = await page.savedFile()
  assert.deepEqual([file.name, file.operationId, file.text], ['Test game 1.wittyplay', 'downloadGameSidecar', '{"wittyplay":2}'])
})

scenario('Write out writes the standard files and says which', file({ writeoutGameSidecar: { files: ['gamelist.xml'], kept: ['box.png'] } }), async (page) => {
  await page.click('button', 'Write out to standard files')
  assert.deepEqual((await page.called('writeoutGameSidecar')).body, { overwrite: false })
  assert.equal((await page.askedFor('notify')).text, 'Written: gamelist.xml. Kept as they were: box.png')
})

const choose = (page) => page.chooseFile('input[accept=".wittyplay"]', 'shared.wittyplay', '{"wittyplay":2}')

scenario('Import sends the chosen file', file({ importGameSidecar: SAVED }), async (page) => {
  await page.find('button', 'Import…')
  await choose(page)
  const call = await page.called('importGameSidecar')
  assert.deepEqual([call.path, call.query, call.body.file.text], [{ id: '301' }, {}, '{"wittyplay":2}'])
  assert.equal((await page.askedFor('notify')).text, 'Imported.')
})

const OTHER = problem(409, 'PLAY409', 'This .wittyplay was made for another dump of this game.')

scenario('a file made for another dump is only used when told to', file({ importGameSidecar: ({ query }) => (query.force ? SAVED : OTHER) }), async (page) => {
  await page.find('button', 'Import…')
  await choose(page)
  await page.find('alertdialog', 'Use it anyway?')
  await page.click('button', 'Use it')
  const call = await page.called('importGameSidecar', { nth: 1 })
  assert.deepEqual(call.query, { force: '1' })
  assert.equal((await page.askedFor('notify')).text, 'Imported.')
  page.session.errors.length = 0
})

scenario('a file made for another dump is left out when cancelled', file({ importGameSidecar: OTHER }), async (page) => {
  await page.find('button', 'Import…')
  await choose(page)
  await page.click('button', 'Cancel')
  await page.none('alertdialog', 'Use it anyway?')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'importGameSidecar').length, 1)
  page.session.errors.length = 0
})

scenario('a file that cannot be opened says so and offers another go', file({ getGameSidecar: ({ n }) => (n === 1 ? problem(422, 'PLAY422', 'The .wittyplay is not readable.') : FILE) }), async (page) => {
  await page.see('The .wittyplay is not readable.')
  await page.click('button', 'Try again')
  await page.find('heading', 'Test game 1.wittyplay')
  page.session.errors.length = 0
})


scenario('in couch mode Escape closes the console picker and stays on the game', { view: 'couch', params: { path: '/big/game/301' }, routes: routes({ listGameVersions: VERSIONS }) }, async (page) => {
  await advanced(page)
  await page.click('button', 'Wrong console')
  await page.find('group', 'Which console this game is for')
  await page.press('Escape')
  await page.none('group', 'Which console this game is for')
  await page.find('heading', 'Test game 1')
})
