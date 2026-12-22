// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Putting a games library right (PLAY-636): the banner and its lists, what can be done with each file, how an import is
// going, and "Fix this game" on a game's own page.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { GAME, gameDetails, importState, metaStatus, reviewAnswer, reviewRows, settingsStore } from './fixtures/admin.mjs'
import { everyView } from './fixtures/views.mjs'

/** A games library (the games view as the server's library page places it) over a list of files that apply changes. */
function library(more = {}, { rows = reviewRows(), admin = true } = {}) {
  let list = rows
  const settings = settingsStore()
  return {
    view: 'games',
    admin,
    params: { library: '7' },
    routes: {
      ...everyView('games').routes,
      getGameSettings: settings.get,
      reviewGamesLibrary: ({ query }) => reviewAnswer(list, query.kind),
      applyGamesReview: ({ body }) => {
        const known = list.filter((r) => body.ids.includes(r.id))
        list = list.flatMap((r) => {
          if (!body.ids.includes(r.id)) return [r]
          if (body.action === 'ignore') return [{ ...r, kind: 'ignored' }]
          return [] // added, or taken back: the next scan sorts it out
        })
        return { applied: known.length }
      },
      ...more,
    },
  }
}

const openList = async (page, button = 'Take a look') => {
  await page.settled() // the games arrive under the banner and above it, and move its button
  await page.click('button', button)
  await page.see('Files that didn’t become games')
  // The dialog grows, and so moves, when its rows arrive.
  await page.until('the list', () => page.eval("!!document.querySelector('.gr-dialog .spec-row')"))
}
const tab = (page, name) => page.click('tab', new RegExp('^' + name))
const applied = async (page, nth, body) => {
  const c = await page.called('applyGamesReview', { nth })
  assert.deepEqual([c.path, c.body], [{ id: '7' }, body])
}
const dialogText = (page) => page.eval("document.querySelector('.gr-dialog')?.innerText ?? ''")

scenario('the banner says how many files need a look, and the four lists are counted', () => library(), async (page) => {
  await page.see('3 files need a look.')
  await openList(page)
  await page.see('maybe one.bin')
  await page.see('odd/maybe one.bin · Nothing says what console it is for')
  assert.deepEqual(await page.eval("[...document.querySelectorAll('.gr-dialog [role=tab]')].map((t) => t.textContent.replace(/\\s+/g, ' ').trim())"), ['Needs a look 3', 'Can’t play 1', 'Left out 3', 'You said no 1'])
  assert.equal((await page.called('reviewGamesLibrary', { where: (c) => c.query.limit === '500' })).query.kind, 'needs')
  // The files the other lists hold are not in this one.
  assert.ok(!(await dialogText(page)).includes('startup.rom'))
})

scenario('one file is added as the console suggested, and leaves the list', () => library(), async (page) => {
  await openList(page)
  await page.click('button', 'maybe two.bin is a A game')
  await applied(page, 0, { ids: [12], action: 'add', console: 'nes' })
  await page.see('Added maybe two.bin as a A game.')
  await page.until('the row to go', async () => !(await dialogText(page)).includes('maybe two.bin ·') && !(await page.all('button', 'maybe two.bin is a A game')).length)
  await page.see('2 files need a look.')
})

scenario('a whole group is added at once', () => library(), async (page) => {
  await openList(page)
  await page.click('button', 'Add all 2 as A games')
  await applied(page, 0, { ids: [11, 12], action: 'add', console: 'nes' })
  await page.see('Added 2 files as A games.')
  await page.gone('maybe one.bin')
})

scenario('another console is chosen for a file, and Escape closes the choice without closing the list', () => library(), async (page) => {
  await openList(page)
  await page.click('button', 'Another console for maybe three.bin')
  await page.see('Console for maybe three.bin')
  await page.press('Escape')
  await page.gone('Console for maybe three.bin')
  await page.see('Files that didn’t become games')
  await page.click('button', 'Another console for maybe three.bin')
  await page.click('button', 'Cancel')
  await page.gone('Console for maybe three.bin')
  await page.click('button', 'Another console for maybe three.bin')
  await page.click('button', 'Test console B')
  await applied(page, 0, { ids: [13], action: 'add', console: 'gb' })
  await page.see('Added maybe three.bin as a Test console B game.')
})

scenario('a file said not to be a game is listed under You said no, and can be taken back', () => library(), async (page) => {
  await openList(page)
  await page.click('button', 'maybe one.bin is not a game')
  await applied(page, 0, { ids: [11], action: 'ignore' })
  await page.see('maybe one.bin won’t be listed.')
  await tab(page, 'You said no')
  await page.see('holiday photos.zip')
  await page.see('maybe one.bin')
  await page.click('button', 'Take back saying holiday photos.zip isn’t a game')
  await applied(page, 1, { ids: [41], action: 'forget' })
  await page.see('Taken back. The library is being scanned again.')
  await page.until('it to leave the list', async () => !(await page.all('button', 'Take back saying holiday photos.zip isn’t a game')).length)
})

scenario('left out files say what they are, and a copy offers nothing to do', () => library(), async (page) => {
  await openList(page)
  await tab(page, 'Left out')
  await page.see('startup.rom')
  const text = await dialogText(page)
  for (const word of ['BIOS', 'Copies', 'Other files', 'The same file as another one']) assert.ok(text.includes(word), word)
  assert.equal((await page.all('button', 'Another console for twin.nes')).length, 0)
  assert.equal((await page.all('button', 'twin.nes is a A game')).length, 0)
  await page.click('button', 'notes.dat is a B game')
  await applied(page, 0, { ids: [33], action: 'add', console: 'gb' })
})

scenario('a game that cannot play says why and opens its own page', () => library({ getGame: GAME, listGameSaves: [], listGameEmulators: { emulators: [] }, checkGame: { ok: true }, getGameMetadata: gameDetails(), getGameMeta: { favourite: false, note: '', plays: 0, lastPlayed: 0, cheats: [] }, listGameVersions: { versions: [] } }), async (page) => {
  await openList(page)
  await tab(page, 'Can’t play')
  await page.see('locked game.disc')
  await page.see('It is copy protected')
  await page.see('Open the game')
  await page.click('link', /locked game\.disc/)
  assert.deepEqual((await page.called('getGame')).path, { id: '301' })
})

scenario('when nothing needs a look the banner says what was left out, and an empty list says so', () => library({}, { rows: reviewRows().filter((r) => r.kind !== 'needs' && r.kind !== 'blocked') }), async (page) => {
  await page.see('4 files in these folders aren’t games, and were left out.')
  await openList(page, 'See what')
  await page.see('startup.rom')
  await tab(page, 'Needs a look')
  await page.see('Nothing needs a look')
})

scenario('a change that is refused is said and the file stays', () => library({ applyGamesReview: problem(500, 'PLAY500', 'It could not be kept.') }), async (page) => {
  await openList(page)
  await page.click('button', 'maybe two.bin is a A game')
  const said = await page.askedFor('notify')
  assert.match(said.text, /could not be kept/)
  await page.see('maybe two.bin')
})

scenario('the WittyPlay library shows the same banner and list', () => ({ ...library(), params: {} }), async (page) => {
  await page.see('3 files need a look.')
  await openList(page)
  await page.see('maybe one.bin')
})

scenario('a person who is not an administrator sees no banner and asks for no list', () => library({}, { admin: false }), async (page) => {
  await page.see('Test game 1')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'reviewGamesLibrary' || c.op === 'getGamesImport').length, 0)
  assert.equal((await page.all('button', 'Take a look')).length, 0)
})

// ---- how the import is going ----

const going = (first, then) => library({ getGamesImport: ({ n }) => importState(n === 1 ? first : then) })

scenario('how far the details have got is shown, and goes away when done', () => going({ lookup: metaStatus({ running: true, total: 40, pending: 30, matched: 6 }) }, {}), async (page) => {
  await page.see('Finding details: 10 of 40 games')
  assert.equal((await page.find('progressbar', 'How far the import has got')).valuemax, 1)
  await page.see('It carries on by itself in the background')
  await page.see('Finding out about the games.')
  assert.equal(await page.eval("Number(document.querySelector('.gr-import [role=progressbar]').getAttribute('aria-valuenow'))"), 0.25)
  await page.called('getGamesImport', { nth: 1 })
  await page.gone('Finding details')
  await page.see('The games have finished importing.')
})

scenario('games recognised before online sources are asked are said as recognised', () => going({ lookup: metaStatus({ running: true, total: 40, pending: 30, matched: 25 }) }, {}), async (page) => {
  await page.see('25 of 40 games recognised. Asking online sources for more about them: 10 done')
})

scenario('pictures still to fetch are counted', () => going({ lookup: metaStatus({ total: 40, pictures: 3 }) }, {}), async (page) => {
  await page.see('Fetching pictures: 3 games to go')
})

scenario('a module with no lookup worker answers lookup null and the page still draws', () => library({ getGamesImport: { scanning: false, scan: null, lookup: null, review: {}, games: {} } }), async (page) => {
  await page.called('getGamesImport')
  await page.see('3 files need a look.')
})

scenario('unmatched games can be shown, and a key is suggested', () => library({ getGameMetaStatus: metaStatus({ total: 10, matched: 7, keysSet: false }) }), async (page) => {
  await page.see('3 games have no match.')
  await page.see('Add a key for better matches.')
  await page.click('button', 'Show them')
  await page.see('Showing games with no match.')
  await page.called('listGames', { where: (c) => c.query.unmatched === '1' })
  await page.click('link', 'Choose a source')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'metadata' })
  await page.click('button', 'Don\'t show this again')
  await page.gone('Add a key for better matches.')
})

// ---- fix this game ----

function game(more = {}, details = gameDetails(), versions = { versions: [{ id: 301, label: 'First print', current: true }, { id: 302, label: 'Second print' }], discs: [{ disc: 1, name: 'Disc one' }, { disc: 2, name: 'Disc two' }] }) {
  return {
    ...library(),
    params: { item: '301' },
    routes: {
      ...library().routes,
      getGame: GAME,
      listGameSaves: [],
      listGameEmulators: { emulators: [] },
      checkGame: { ok: true },
      getGameMetadata: details,
      getGameMeta: { favourite: false, note: '', plays: 0, lastPlayed: 0, cheats: [] },
      listGameVersions: versions,
      putGameConsole: ({ body }) => ({ console: body.console }),
      markNotAGame: { ok: true },
      splitGame: { ok: true },
      pickGameVersion: ({ body }) => ({ entry: body.entry }),
      ...more,
    },
  }
}
const openFix = async (page) => {
  // The page below grows as its parts arrive.
  await page.see('Set up controllers')
  await page.settled()
  await page.click('DisclosureTriangle', 'Fix this game, files and advanced')
  await page.see('Wrong console')
}

scenario('a game’s page says how its console was worked out, its discs and its other versions', () => game(), async (page) => {
  await openFix(page)
  await page.see('Going by the kind of file it is, 80% sure. The name ends in .nes.')
  await page.see('2 discs.')
  await page.see('Disc one, Disc two')
  await page.see('Second print')
})

scenario('the wrong console is put right', () => game(), async (page) => {
  await openFix(page)
  await page.click('button', 'Wrong console')
  await page.click('button', 'Test console B')
  const c = await page.called('putGameConsole')
  assert.deepEqual([c.path, c.body], [{ id: '301' }, { console: 'gb' }])
  assert.match((await page.askedFor('notify')).text, /It’s a Test console B game now\./)
  await page.called('listGameVersions', { nth: 1 })
})

scenario('a file that is not a game is left out', () => game(), async (page) => {
  await openFix(page)
  await page.click('button', 'It isn’t a game')
  assert.deepEqual((await page.called('markNotAGame')).path, { id: '301' })
  assert.match((await page.askedFor('notify')).text, /won’t be listed/)
})

scenario('another version becomes a game of its own', () => game(), async (page) => {
  await openFix(page)
  await page.click('button', 'Make Second print a game of its own')
  assert.deepEqual((await page.called('splitGame')).path, { id: '302' })
  assert.match((await page.askedFor('notify')).text, /game of its own now/)
})

scenario('the version inside an archive that plays is chosen', () => game({}, gameDetails(), { versions: [{ id: 301, label: '', current: true }], inside: [{ entry: 'a/one.nes', label: 'One', current: true }, { entry: 'a/two.nes', label: 'Two', altered: true }] }), async (page) => {
  await openFix(page)
  await page.see('Which version in this archive to play')
  await page.see('Plays now')
  await page.click('button', /Two \(altered\)/)
  const c = await page.called('pickGameVersion')
  assert.deepEqual([c.path, c.body], [{ id: '301' }, { entry: 'a/two.nes' }])
  assert.match((await page.askedFor('notify')).text, /This version plays from now on\./)
})

scenario('a game that cannot play says why on its page', () => game({}, gameDetails({ problem: 'encrypted', problemText: 'This disc is copy protected.' })), async (page) => {
  await page.see('This game can’t play as it is')
  await page.see('This disc is copy protected.')
})

scenario('someone else only gets links to the other versions', () => ({ ...game(), admin: false }), async (page) => {
  await page.see('Other versions of this game')
  await page.see('Second print')
  assert.equal((await page.all('button', 'Wrong console')).length, 0)
})

// ---- which game it is ----

const found = (id, title, more = {}) => ({ source: 'libretro', id, title, year: 1990, poster: '', score: 92, ...more })
const matching = () => game({
  searchGameMetadata: ({ query }) => ({ results: query.q === 'Test game 1' ? [found('a1', 'Test game 1')] : [found('b2', 'Another name')], failed: query.q === 'Test game 1' ? [] : ['RAWG'] }),
  matchGameMetadata: { ok: true },
  unmatchGameMetadata: { ok: true },
  refreshGameMetadata: { started: true },
})

scenario('the right game is searched for by name, with Enter or the button, and chosen', () => matching(), async (page) => {
  await openFix(page)
  await page.click('button', 'Fix match')
  await page.see('Which game is this?')
  await page.see('92% alike')
  await page.type('textbox', 'Game\'s name', 'Another')
  await page.press('Enter')
  await page.called('searchGameMetadata', { where: (c) => c.query.q === 'Another' })
  await page.see('Another name')
  await page.see('RAWG didn’t answer.')
  await page.type('textbox', 'Game\'s name', 'Once more')
  await page.click('button', 'Search')
  await page.called('searchGameMetadata', { where: (c) => c.query.q === 'Once more' })
  await page.click('button', /Another name/)
  const c = await page.called('matchGameMetadata')
  assert.deepEqual([c.path, c.body], [{ id: '301' }, { source: 'libretro', id: 'b2', lock: true }])
  await page.gone('Which game is this?')
})

scenario('a match is locked, or said to be none', () => matching(), async (page) => {
  await openFix(page)
  await page.click('button', 'Lock')
  assert.deepEqual((await page.called('matchGameMetadata')).body, { lock: true })
  await page.click('button', 'Fix match')
  await page.click('button', 'It has no match')
  assert.deepEqual((await page.called('unmatchGameMetadata')).path, { id: '301' })
  await page.gone('Which game is this?')
})

{
  let stopped = false
  const found = { files: 4851, items: 1200, found: 1204, consoles: { nes: 1200 } }
  scenario('a scan says how far it has got, and Stop the scan stops it', () => library({
    getGamesImport: () => importState(stopped ? {} : { scanning: true, scan: found }),
    cancelGamesScan: () => { stopped = true; return {} },
  }), async (page) => {
    await page.see('Scanning: 4,851 files looked at, 1,204 games found')
    await page.see('Going through the games folders.')
    await page.click('button', 'Stop the scan')
    assert.deepEqual((await page.called('cancelGamesScan')).path, { id: '7' })
    await page.gone('Scanning:')
    await page.none('button', 'Stop the scan')
  })
}
