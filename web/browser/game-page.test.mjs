// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game's page in the games and couch views, used as a person does (PLAY-615, 623, 626): Play, Resume, saves, settings,
// emulators, cheats and favourites, and what each asks of the module and of the host.
import assert from 'node:assert/strict'
import { problem, scenario as atOnce } from './driver.mjs'
import { CHECK, GAME_ROUTES, ITEM, MINE, SAVES, routes, save, scenario } from './fixtures/game.mjs'
import { picture } from './png.mjs'

const game = (more = {}, o = {}) => ({ view: 'games', params: { game: '301' }, routes: routes(more), ...o })
const resume = { view: 'player', params: { resume: '1', item: '301' } }
const ready = (page) => page.see('Test game 1')

// ---- what is shown ----

scenario('the game page says what the game is and what it needs', game(), async (page) => {
  await page.find('heading', 'Test game 1')
  for (const words of ['A made-up game about testing.', 'Test board 12', 'Other board T', 'Test publisher', 'Up to 2', '1 cheat saved for this game', 'Runs on your server', 'Test core', 'Up to 2 players on one screen']) await page.see(words)
  await page.find('button', 'Save states 4 saved')
  await page.find('button', 'Add to favourites')
})

scenario('a game that cannot play says why and offers no Play', game({ checkGame: { ready: false, reason: 'encrypted', message: 'The copy is locked.', bios: [] } }), async (page) => {
  await page.see('This copy is encrypted')
  await page.see('The copy is locked.')
  await page.none('link', 'Play')
  await page.none('link', 'Resume')
})

scenario('a game page that cannot load offers to try again', game({ getGame: ({ n }) => (n === 1 ? problem(503, 'PLAY503', 'busy') : ITEM) }), async (page) => {
  await page.see('This game couldn’t be loaded')
  await page.click('button', 'Try again')
  await ready(page)
  await page.called('getGame', { nth: 1 })
  // The first failure is what the test made happen.
  page.session.errors.length = 0
})

// ---- opening the player (PLAY-626): the page asks the host, and the host decides which player ----

for (const platform of ['web', 'ios', 'android', 'tv']) {
  scenario(`on ${platform}, Play asks the host to play the game`, game({ listGameSaves: [] }, { platform }), async (page) => {
    await page.click('link', 'Play')
    assert.deepEqual(await page.askedFor('play'), { item: '301' })
    await page.settled()
    assert.equal(page.asked.filter((a) => a.method === 'navigate').length, 0)
    await page.find('heading', 'Test game 1')
  })
  scenario(`on ${platform}, Resume and Start over open the player with how to start`, game({}, { platform }), async (page) => {
    await page.click('link', 'Resume')
    assert.deepEqual(await page.askedFor('navigate'), resume)
    await page.click('link', 'Start over')
    assert.deepEqual(await page.askedFor('play'), { item: '301' })
  })
}

scenario('a profile that always resumes gets Resume', game({ getGameSettings: { resolved: { values: { 'states.resume': 'always' }, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 } }), async (page) => {
  await page.click('link', 'Resume')
  assert.deepEqual(await page.askedFor('navigate'), resume)
})

scenario('a profile that never resumes gets Play, which starts fresh', game({ getGameSettings: { resolved: { values: { 'states.resume': 'never' }, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 } }), async (page) => {
  await page.click('link', 'Play')
  assert.deepEqual(await page.askedFor('play'), { item: '301' })
})

scenario('Start with default settings opens the player in safe mode', game(), async (page) => {
  await page.click('button', 'More')
  await page.click('menuitem', 'Start with default settings')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player', params: { resume: '1', safe: '1', item: '301' } })
})

// ---- save states ----

const saves = async (page) => {
  await page.click('button', /^Save states/)
  await page.find('dialog', 'Save states')
  await page.settled()
}

scenario('a save in a slot loads that slot, and the last place resumes', game(), async (page) => {
  await saves(page)
  await page.click('link', /^Load Before the boss, saved /)
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player', params: { slot: '1', item: '301' } })
  await page.click('link', /^Load Moment 2, saved /)
  assert.deepEqual(await page.askedFor('navigate', { nth: 1 }), { view: 'player', params: { slot: '2', item: '301' } })
  await page.click('link', /^Load Before you loaded, saved /)
  assert.deepEqual(await page.askedFor('navigate', { nth: 2 }), { view: 'player', params: { slot: '100', item: '301' } })
  await page.click('link', /^Resume Where you left off, saved /)
  assert.deepEqual(await page.askedFor('navigate', { nth: 3 }), resume)
})

scenario('only numbered slots can be renamed', game(), async (page) => {
  await saves(page)
  await page.find('button', 'Rename Before the boss')
  await page.find('button', 'Rename Moment 2')
  await page.none('button', 'Rename Where you left off')
  await page.none('button', 'Rename Before you loaded')
})

scenario('renaming a save sends the name and shows it', game({ renameGameSave: ({ body }) => save(2, { name: body.name }) }), async (page) => {
  await saves(page)
  await page.click('button', 'Rename Moment 2')
  await page.type('textbox', 'Name', '  Halfway  ')
  await page.click('button', 'Rename')
  const call = await page.called('renameGameSave')
  assert.deepEqual([call.path, call.body], [{ id: '301', slot: '2' }, { name: 'Halfway' }])
  await page.find('button', 'Rename Halfway')
})

scenario('Enter in the name field renames too', game({ renameGameSave: ({ body }) => save(2, { name: body.name }) }), async (page) => {
  await saves(page)
  await page.click('button', 'Rename Moment 2')
  await page.type('textbox', 'Name', 'Halfway')
  await page.press('Enter')
  assert.deepEqual((await page.called('renameGameSave')).body, { name: 'Halfway' })
  await page.find('button', 'Rename Halfway')
})

scenario('cancelling a rename changes nothing', game(), async (page) => {
  await saves(page)
  await page.click('button', 'Rename Before the boss')
  await page.click('button', 'Cancel')
  await page.none('textbox', 'Name')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'renameGameSave').length, 0)
})

scenario('deleting a save asks first, and only deletes when told to', game({ deleteGameSave: { ok: true }, listGameSaves: ({ n }) => (n === 1 ? SAVES : SAVES.filter((s) => s.slot !== 1)) }), async (page) => {
  await saves(page)
  await page.click('button', 'Delete Before the boss')
  await page.see('This save can’t be brought back.')
  await page.click('button', 'Cancel')
  await page.gone('This save can’t be brought back.')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'deleteGameSave').length, 0)
  await page.click('button', 'Delete Before the boss')
  await page.click('button', 'Delete')
  assert.deepEqual((await page.called('deleteGameSave')).path, { id: '301', slot: '1' })
  await page.none('button', 'Delete Before the boss')
})

const bytes = (words) => ({ contentType: 'application/octet-stream', base64: Buffer.from(words).toString('base64') })

scenario('a save state is saved for the person, from its own file route', game({ exportGameSave: bytes('made-up state') }), async (page) => {
  await saves(page)
  await page.click('button', 'Download Moment 2')
  assert.deepEqual((await page.called('exportGameSave')).path, { id: '301', slot: '2' })
  const file = await page.savedFile()
  assert.deepEqual([file.operationId, file.type, file.text], ['exportGameSave', 'application/octet-stream', 'made-up state'])
  assert.match(file.name, /^Test game 1 .*Moment 2.*\.state$/)
})

scenario('a game with no saves says where they come from', game({ listGameSaves: [] }), async (page) => {
  await page.click('button', 'Save states')
  await page.see('Nothing saved yet.')
})

// ---- battery save ----

const PICK = `HTMLInputElement.prototype.click = function () {
  if (this.type !== 'file') return HTMLElement.prototype.click.call(this)
  const files = new DataTransfer()
  files.items.add(new File(['made-up battery'], 'test.srm'))
  this.files = files.files
  this.onchange && this.onchange()
}`

scenario('a battery save can be downloaded and replaced', game({ getGameMeta: { ...MINE, hasBattery: true }, exportGameBattery: bytes('made-up battery save'), importGameBattery: { ok: true } }, { init: PICK }), async (page) => {
  await page.click('DisclosureTriangle', /Files and advanced|Fix this game, files and advanced/)
  await page.click('button', 'Download battery save')
  assert.deepEqual((await page.called('exportGameBattery')).path, { id: '301' })
  const file = await page.savedFile()
  assert.deepEqual([file.name, file.operationId, file.text], ['Test game 1.srm', 'exportGameBattery', 'made-up battery save'])
  await page.click('button', 'Replace battery save…')
  const call = await page.called('importGameBattery')
  assert.equal(call.body.file.text, 'made-up battery')
  assert.match((await page.askedFor('notify')).text, /Battery save replaced/)
})

// ---- favourites and notes ----

scenario('Favourite and your notes are saved', game({ putGameMeta: ({ body }) => ({ ...MINE, ...body }) }), async (page) => {
  await page.click('button', 'Add to favourites')
  let call = await page.called('putGameMeta')
  assert.deepEqual([call.path, call.body], [{ id: '301' }, { favourite: true }])
  await page.find('button', 'Favourite')
  await page.type('textbox', 'Your notes', 'Door code 12')
  await page.click('heading', 'Test game 1')
  call = await page.called('putGameMeta', { nth: 1 })
  assert.deepEqual(call.body, { note: 'Door code 12' })
})

// ---- other ways to play ----

const EMUS = { emulators: [
  { id: 'test_emu', name: 'Test emulator', version: '1.0', stream: 'webrtc', ready: true },
  { id: 'test_emu_b', name: 'Test emulator B', version: '', stream: 'webrtc', experimental: true, ready: false, why: 'It needs firmware of your own.' },
] }

scenario('standalone emulators can start the game, or say why not', game({ listGameEmulators: EMUS }), async (page) => {
  await page.find('group', 'Other ways to play this game')
  await page.see('It needs firmware of your own.')
  await page.see('Experimental')
  await page.none('button', 'Play with Test emulator B')
  await page.click('button', 'Play with Test emulator')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player', params: { emulator: 'test_emu', item: '301' } })
})

scenario('a game only an emulator plays has Play with it as its main button', game({ checkGame: { ...CHECK, core: undefined, emulator: { id: 'test_emu', name: 'Test emulator' } } }), async (page) => {
  await page.click('link', 'Play with Test emulator')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player', params: { emulator: 'test_emu', item: '301' } })
  await page.none('link', 'Start over')
})

scenario('an emulator’s settings open for this game', game({
  listGameEmulators: EMUS,
  getDockerEmulatorSettings: { emulator: 'test_emu', name: 'Test emulator', schema: [], admin: {}, user: {}, effective: {}, canAdmin: true },
}), async (page) => {
  await page.click('button', 'Test emulator settings')
  const call = await page.called('getDockerEmulatorSettings')
  assert.deepEqual([call.path, call.query], [{ id: 'test_emu' }, { game: '301' }])
  await page.find('dialog', /Test emulator/)
})

// ---- cheats ----

const CHEATS = [{ label: 'Lives', code: 'AAAA-BBBB', enabled: true }]
scenario('cheats can be added, turned off and removed', game({ getGameCheats: CHEATS, putGameCheats: ({ body }) => body.cheats }), async (page) => {
  await page.click('button', 'Cheats and settings')
  await page.find('dialog', 'Settings for Test game 1')
  await page.click('tab', 'Cheats')
  await page.called('getGameCheats')
  await page.click('checkbox', 'Lives')
  let call = await page.called('putGameCheats')
  assert.deepEqual([call.path, call.body], [{ id: '301' }, { cheats: [{ ...CHEATS[0], enabled: false }] }])
  await page.type('textbox', 'Cheat name', 'Energy')
  await page.type('textbox', 'Cheat code', 'CCCC-DDDD')
  await page.click('button', 'Add')
  call = await page.called('putGameCheats', { nth: 1 })
  assert.deepEqual(call.body.cheats[1], { label: 'Energy', code: 'CCCC-DDDD', enabled: true })
  await page.click('button', 'Remove Lives')
  call = await page.called('putGameCheats', { nth: 2 })
  assert.deepEqual(call.body.cheats.map((c) => c.label), ['Energy'])
  await page.press('Escape')
  await page.none('dialog', 'Settings for Test game 1')
})

// ---- controls ----

scenario('Set up controllers goes to the host’s controllers view for this console', game(), async (page) => {
  await page.click('link', 'Set up controllers')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'controllers', params: { console: 'nes' } })
})

// ---- the TV screens (PLAY-623): /games/game/:id is the game's page, worked with a remote ----

const TV = `Object.defineProperty(navigator, 'userAgent', { get: () => 'Mozilla/5.0 (Linux; TV) Chrome' })`
const tv = (more = {}) => ({ view: 'games', params: { path: '/games/game/301' }, routes: routes(more), platform: 'tv', init: TV })
const focused = (page, name) => page.until(`focus on ${name}`, () => page.eval(`document.activeElement?.textContent.trim() === ${JSON.stringify(name)}`))

scenario('on a TV the main button has focus, and OK resumes', tv(), async (page) => {
  await focused(page, 'Resume')
  await page.press('Enter')
  assert.deepEqual(await page.askedFor('navigate'), resume)
})

{
  let arrive
  const slow = new Promise((ok) => (arrive = ok))
  // A console not known to play here: Play waits for the game's own check, so it is the last thing to arrive.
  const consoles = GAME_ROUTES.listGameConsoles.map((c) => ({ ...c, ready: false }))
  atOnce('on a TV the main button takes focus even when it is the last to arrive', tv({ checkGame: () => slow, listGameConsoles: consoles }), async (page) => {
    await page.until('the page to start on the saved states', () => page.eval(`document.activeElement?.textContent.trim().startsWith('Save states')`))
    arrive(CHECK)
    await focused(page, 'Resume')
  })
}

scenario('on a TV a game with no saves has focus on Play, and OK plays', tv({ listGameSaves: [] }), async (page) => {
  await focused(page, 'Play')
  await page.press('Enter')
  assert.deepEqual(await page.askedFor('play'), { item: '301' })
})

scenario('on a TV the save states open with the first save chosen, OK loads it, and Back closes them', tv(), async (page) => {
  await focused(page, 'Resume')
  await page.click('button', /^Save states/)
  await page.until('focus on the first save', () => page.eval(`document.activeElement?.getAttribute('aria-label')?.startsWith('Resume Where you left off')`))
  await page.press('Escape')
  await page.none('dialog', 'Save states')
  await page.until('focus back on the button', () => page.eval(`document.activeElement?.textContent.includes('Save states')`))
  await page.press('Enter')
  await page.find('dialog', 'Save states')
  await page.until('focus on the first save', () => page.eval(`document.activeElement?.getAttribute('aria-label')?.startsWith('Resume')`))
  await page.press('Enter')
  assert.deepEqual(await page.askedFor('navigate'), resume)
})

// ---- couch ----

scenario('the couch game page plays and resumes, and leaves editing the game’s file to the desktop', { view: 'couch', params: { path: '/big/game/301' }, routes: routes({ listGameSaves: SAVES }) }, async (page) => {
  await page.click('link', 'Resume')
  assert.deepEqual(await page.askedFor('navigate'), resume)
  await page.click('link', 'Start over')
  assert.deepEqual(await page.askedFor('play'), { item: '301' })
  await page.click('DisclosureTriangle', /files and advanced/i)
  await page.see('limited to the desktop')
  await page.none('link', 'Edit its .wittyplay file…')
})


// ---- the plain item page, and the resume card under the buttons ----

scenario('the item page’s Resume button and Where you left off card are each pressable', ({ view: 'games', params: { item: '301' }, routes: routes() }), async (page) => {
  await page.click('link', 'Resume')
  assert.deepEqual(await page.askedFor('navigate'), resume)
  await page.click('link', /^Resume from /)
  assert.deepEqual(await page.askedFor('navigate', { nth: 1 }), resume)
})

// ---- artwork and details, which an administrator changes ----

const POSTER = '/items/301/artwork/file?ref=https%3A%2F%2Fexample.org%2Fposter.png'

scenario('new artwork is chosen from what the module offers and sent back as its address', game({
  listGameArtwork: ({ query }) => ({ candidates: query.kind === 'poster' ? [{ url: POSTER, source: 'Test source' }] : [], warning: 'Other source couldn\u2019t answer just now.' }),
  getGameArtworkFile: picture(),
  putGame: ITEM,
}), async (page) => {
  await ready(page)
  await page.click('button', 'More')
  await page.click('menuitem', 'Change artwork')
  await page.see('Other source couldn\u2019t answer just now.')
  const file = await page.called('getGameArtworkFile')
  assert.deepEqual([file.path, file.query], [{ id: '301' }, { ref: 'https://example.org/poster.png' }])
  await page.click('button', /Test source/)
  await page.click('button', 'Apply')
  const put = await page.called('putGame')
  assert.deepEqual([put.path, put.body], [{ id: '301' }, { poster: POSTER }])
})

scenario('typed details are sent as only what changed', game({ putGame: ITEM }), async (page) => {
  await ready(page)
  await page.click('button', 'More')
  await page.click('menuitem', 'Edit details')
  await page.type('textbox', 'Title', ' again')
  await page.click('button', 'Save')
  const put = await page.called('putGame')
  assert.deepEqual([put.path, Object.keys(put.body)], [{ id: '301' }, ['title']])
})
