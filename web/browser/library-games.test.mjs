// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The games home: in the app's plain look (a library's own page), and in the TV frame (/games, /games/library/:id). Sorts, filters,
// letters, couch mode, the shelves and their states, and the looks of the shelves, used as a person would.
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { everyView } from './fixtures/views.mjs'
import { CONSOLES, GAMES, LIBRARIES, closeTip, drawn, facets, game, gamePage, home, listGames, routes } from './fixtures/library.mjs'

const all = (more = {}) => ({ ...everyView('games').routes, ...routes(), ...gamePage, ...more })
const plain = (more = {}, extra = {}) => () => ({ view: 'games', params: { library: '7' }, routes: all(more), ...extra })
const tv = (path = '/games', more = {}, extra = {}) => () => ({ view: 'games', params: { path }, routes: all(more), ...extra })
const grid = ['list', /: games$/]
const sorts = ['group', 'Sort']
// The grid draws only the rows near the screen, so it is scrolled to first, as a person would.
const listed = async (page, titles) => {
  await page.until('the grid', () => page.eval("!!document.querySelector('.gm-vgrid')"))
  await page.eval("document.querySelector('.gm-vgrid').scrollIntoView({ block: 'center' })")
  await drawn(page, 'link', grid, titles.map((t) => `Test game ${t}`))
}
// The grid's own requests (a page of 120), not a shelf's.
const gridQuery = async (page, what, where) => (await page.called('listGames', { where: (c) => c.query.limit === '120' && where(c.query) })).query
const shelves = (page) => page.eval("[...document.querySelectorAll('.gm-shelf')].map((s) => s.getAttribute('aria-label'))")
const shelfGames = (page, label) => page.eval(`[...document.querySelectorAll('.gm-shelf[aria-label=${JSON.stringify(label)}] [data-gm-item]')].map((e) => Number(e.dataset.gmItem))`)
const openHome = async (page, more) => {
  // Each console's shelf comes once its games do; the first is the console with the most games.
  await page.until('the shelves', async () => { const s = await shelves(page); return s.length > 4 && (s.includes('A') || s.includes('N0')) })
  await page.settled()
  if (more) await more()
}

// ---- sorting, filtering and jumping

scenario('the games can be put in every order, which is asked of the server', plain(), async (page) => {
  await openHome(page)
  await listed(page, ['Birch', 'Dune', 'Cedar', 'Apple', 'Elm', 'Fern'])
  assert.equal((await page.find('button', 'Highest rated', { within: sorts })).pressed, true)
  assert.equal((await gridQuery(page, 'rating', (q) => q.sort === 'rating' && !q.desc)).library, '7')

  await page.click('button', 'Newest first', { within: sorts })
  await gridQuery(page, 'released', (q) => q.sort === 'released' && !q.desc)
  await listed(page, ['Dune', 'Fern', 'Cedar', 'Elm', 'Birch', 'Apple'])

  await page.click('button', 'Oldest first', { within: sorts })
  await gridQuery(page, 'earliest first', (q) => q.sort === 'released' && q.desc === '0')
  await listed(page, ['Apple', 'Birch', 'Elm', 'Cedar', 'Fern', 'Dune'])

  await page.click('button', 'A to Z', { within: sorts })
  await gridQuery(page, 'title', (q) => q.sort === 'title' && !q.desc)
  await listed(page, ['Apple', 'Birch', 'Cedar', 'Dune', 'Elm', 'Fern'])

  // The other way round of these two is asked for; the module does not turn them yet, so only the request is checked.
  await page.click('button', 'Z to A', { within: sorts })
  await gridQuery(page, 'title turned', (q) => q.sort === 'title' && q.desc === '1')
  await page.click('button', 'Lowest rated', { within: sorts })
  await gridQuery(page, 'rating turned', (q) => q.sort === 'rating' && q.desc === '0')
  assert.equal((await page.find('button', 'Lowest rated', { within: sorts })).pressed, true)
})

scenario('the orders in Filter and sort: recently added, most played and favourites', plain(), async (page) => {
  await openHome(page)
  const sheet = ['dialog', 'Filter and sort']
  for (const [label, sort, desc, order] of [
    ['Recently added', 'added', undefined, ['Fern', 'Elm', 'Cedar', 'Apple', 'Birch', 'Dune']],
    ['Longest in the library', 'added', '0', null],
    ['Most played', 'played', undefined, ['Birch', 'Apple', 'Elm', 'Cedar', 'Dune', 'Fern']],
    ['Favourites', 'favourites', undefined, ['Elm', 'Apple', 'Birch', 'Cedar', 'Dune', 'Fern']],
  ]) {
    await page.click('button', /Filter$/, { within: sorts })
    await page.click('button', label, { within: sheet })
    await page.click('button', 'Done', { within: sheet })
    await gridQuery(page, label, (q) => q.sort === sort && q.desc === desc)
    if (order) await listed(page, order)
    // The one chosen shows among the chips meanwhile.
    assert.equal((await page.find('button', label, { within: sorts })).pressed, true)
  }
})

scenario('filters narrow the games, show which are in use, and each can be taken off', plain(), async (page) => {
  await openHome(page)
  const sheet = ['dialog', 'Filter and sort']
  await page.click('button', /Filter$/, { within: sorts })
  // Each choice is taken before the next is made: the grid asks again with it.
  for (const [choice, key, value] of [['Racing (4)', 'genre', 'Racing'], ['1990s (4)', 'decade', '1990'], ['2 or more', 'players', '2'], ['7 and up', 'minRating', '7'], ['Test saga (2)', 'series', 'Test saga']]) {
    await page.click('button', choice, { within: sheet })
    await gridQuery(page, key, (q) => q[key] === value) // not a shelf's own request, which has some of these too
  }
  await page.click('button', 'Done', { within: sheet })
  const q = await gridQuery(page, 'all', (q) => q.series === 'Test saga')
  assert.deepEqual([q.genre, q.decade, q.players, q.minRating], ['Racing', '1990', '2', '7'])
  const inUse = ['group', 'Filters in use']
  assert.deepEqual(await page.eval("[...document.querySelector('[aria-label=\"Filters in use\"]').querySelectorAll('.chip, button')].map((c) => c.textContent.trim()).filter(Boolean)"), ['Genre: Racing', 'Series: Test saga', 'Decade: 1990', 'Players: 2', 'Rating: 7'])
  await page.find('button', /Filter \(5\)$/, { within: sorts })
  await listed(page, ['Birch', 'Cedar'])
  await page.click('button', 'Remove Rating filter', { within: inUse })
  await gridQuery(page, 'rating off', (q) => q.series === 'Test saga' && !q.minRating)
  await listed(page, ['Birch', 'Cedar', 'Elm', 'Fern'])
  for (const n of ['Genre', 'Series', 'Decade', 'Players']) {
    await page.click('button', `Remove ${n} filter`, { within: inUse })
    await page.none('button', `Remove ${n} filter`)
  }
  await page.none('group', 'Filters in use')
  await listed(page, ['Birch', 'Dune', 'Cedar', 'Apple', 'Elm', 'Fern'])
})

scenario('filters and a search that match nothing say so, and show every game again', plain(), async (page) => {
  await openHome(page)
  await page.type('searchbox', 'Search these games', 'zzz')
  await page.see('No games match')
  await page.see('Nothing here matches “zzz”.')
  assert.equal((await gridQuery(page, 'q', (q) => q.q === 'zzz')).library, '7')
  await page.click('button', 'Show all games')
  await listed(page, ['Birch', 'Dune', 'Cedar', 'Apple', 'Elm', 'Fern'])
})

const letterGames = [...Array(100)].map((_, i) => game(1000 + i, `Amber ${String(i).padStart(3, '0')}`, 'nes'))
  .concat([...Array(150)].map((_, i) => game(2000 + i, `Moss ${String(i).padStart(3, '0')}`, 'nes')))
  .concat([...Array(50)].map((_, i) => game(3000 + i, `Zinc ${String(i).padStart(3, '0')}`, 'nes')))
scenario('by title, a letter can be jumped to', plain({
  listGames: listGames(letterGames),
  listGameFacets: { ...facets, letters: [{ value: 'A', count: 100 }, { value: 'M', count: 150 }, { value: 'Z', count: 50 }] },
}), async (page) => {
  await openHome(page)
  await page.none('button', 'Jump to a letter', { within: sorts })
  await page.click('button', 'A to Z', { within: sorts })
  await page.click('button', 'Jump to a letter', { within: sorts })
  await page.click('button', 'Z', { within: ['dialog', 'Jump to a letter'] })
  await page.none('dialog')
  await gridQuery(page, 'the page with Z', (q) => q.offset === '240')
  await page.until('the first Z under the focus', async () => (await page.eval("document.activeElement?.textContent ?? ''")).includes('Zinc 000'))
})

scenario('Couch mode asks the host for the couch view', plain(), async (page) => {
  await openHome(page)
  await page.click('link', /^Couch mode/)
  assert.match(JSON.stringify(await page.askedFor('navigate')), /couch/)
})

// ---- the Games page in the frame

const saved = { slot: 0, updatedAt: Math.floor(Date.now() / 1000) - 3600, hasThumb: false }
const playing = [
  { item: { ...GAMES[2], progress: { positionSec: 600 } }, plays: 3, lastPlayed: Math.floor(Date.now() / 1000) - 7200, save: saved },
  { item: GAMES[4], plays: 1, lastPlayed: Math.floor(Date.now() / 1000) - 90000 },
]

scenario('the Games page has where you left off, a shelf for each console and the server’s shelves', tv('/games', { getGamesHome: home({ continue: playing }) }), async (page) => {
  await closeTip(page)
  await openHome(page)
  assert.deepEqual(await shelves(page), ['A', 'B', 'C', 'D', 'Made for two', 'Favourites', 'Recently added', 'Most played', 'Test saga', 'Racing'])
  for (const [query, id] of [['console', 'nes'], ['console', 'gb'], ['players', '2']]) await page.called('listGames', { where: (c) => c.query[query] === id && c.query.limit === '24' && c.query.sort === 'rating' })
  assert.deepEqual(await shelfGames(page, 'A'), [302, 301])
  assert.deepEqual(await shelfGames(page, 'Recently added'), [306, 305])
  assert.deepEqual(await shelfGames(page, 'Racing'), [302, 303, 305, 306])
  assert.equal((await page.called('getGamesHome')).query.library, '7')
  await page.see(/where you left off/i)
  await page.find('link', /^Resume Test game Cedar, B, last played 2 hours ago/)
  // One that can't start yet is not offered as Play.
  await page.find('link', /^Test game Elm, not set up yet, last played yesterday$/, { within: ['region', 'Continue playing'] })
  // The TV look has no search box and no Couch mode button.
  await page.none('searchbox', 'Search these games')
  await page.none('link', /^Couch mode/)
  await page.find('button', 'Return To Server')
})

scenario('resuming from where you left off asks the host to play that game', tv('/games', { getGamesHome: home({ continue: playing }) }), async (page) => {
  await closeTip(page)
  await openHome(page)
  await page.click('link', /^Resume Test game Cedar/)
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player?resume=1&item=303' })
})

for (const [shelf, query] of [['A', { console: 'nes' }], ['Recently added', { sort: 'added' }], ['Made for two', { players: '2' }], ['Racing', { genre: 'Racing' }], ['Test saga', { series: 'Test saga' }]]) {
  scenario(`All on the ${shelf} shelf opens those games of the library`, tv(), async (page) => {
    await closeTip(page)
    await openHome(page)
    await page.click('link', `All of ${shelf}`)
    await gridQuery(page, shelf, (q) => Object.entries(query).every(([k, v]) => q[k] === v))
    // A console, a number of players, a genre and a series narrow the page to their games; an order only sorts it.
    if (!query.sort) await page.gone('Made for two')
  })
}

scenario('a games library on the TV screens keeps the TV frame, and its games open their pages', tv('/games/library/7?console=nes'), async (page) => {
  await closeTip(page)
  await page.find('button', 'Return To Server')
  await page.find('navigation', 'System')
  await page.see('2 games')
  await page.find('heading', /^Test console A/)
  await listed(page, ['Birch', 'Apple'])
  await page.none('searchbox', 'Search these games')
  await page.find('link', 'All consoles')
  await page.click('link', /Test game Birch/, { within: grid })
  await page.called('checkGame', { where: (c) => String(c.path.id) === '302' })
})

scenario('a games library that is not there goes to the Games page', tv('/games/library/99'), async (page) => {
  await closeTip(page)
  await page.find('heading', 'Test games')
  await openHome(page)
})

scenario('with several games libraries, the Games page has a shelf of each and opens one', tv('/games', {
  listGameLibraries: [...LIBRARIES, { ...LIBRARIES[0], id: 8, name: 'Test shelf two' }],
}), async (page) => {
  await closeTip(page)
  await page.find('heading', 'Test games')
  await page.find('heading', 'Test shelf two')
  for (const id of ['7', '8']) assert.deepEqual((await page.called('listGames', { where: (c) => c.query.library === id && c.query.limit === '20' })).query, { library: id, sort: 'rating', limit: '20' })
  await page.click('link', /All games$/, { within: ['region', 'Test shelf two'] })
  await page.called('getGamesHome', { where: (c) => c.query.library === '8' })
})

scenario('with no games library, the Games page says so', tv('/games', { listGameLibraries: [] }), async (page) => {
  await closeTip(page)
  await page.see('No games here yet')
  await page.see('This server has no games library.')
})

// ---- the states of the shelves

scenario('each shelf says how its console plays here: drawn by the processor, to set up, or not on this server', plain(), async (page) => {
  await openHome(page)
  const notes = () => page.eval("Object.fromEntries([...document.querySelectorAll('.gm-shelf')].map((s) => [s.getAttribute('aria-label'), [...s.querySelectorAll('.gm-shelf-note')].map((n) => n.textContent).join()]))")
  const n = await notes()
  assert.deepEqual([n.A, n.B, n.C, n.D], ['', 'Drawn by the processor', 'Needs setting up', 'Not on this server'])
  // Pressing a game says the same, and what can be done.
  await page.click('button', /^Test game Cedar, B/, { within: ['region', 'B'] })
  await page.see('Drawn by the server’s processor, so it can run slower.')
  await page.click('button', /^Test game Elm, C, not set up yet/, { within: ['region', 'C'] })
  await page.find('link', /Needs setting up$/, { within: ['group', 'Test game Elm'] })
  await page.click('button', /^Test game Fern, D, can’t play on this server/, { within: ['region', 'D'] })
  await page.find('link', /Not on this server$/, { within: ['group', 'Test game Fern'] })
})

scenario('someone who is not an administrator is not told a console needs setting up', plain({}, { admin: false }), async (page) => {
  await openHome(page)
  assert.equal(await page.eval("document.querySelector('.gm-shelf[aria-label=C] .gm-shelf-note')"), null)
  assert.equal(await page.eval("document.querySelector('.gm-shelf[aria-label=D] .gm-shelf-note').textContent"), 'Not on this server')
})

scenario('a game in progress is ribboned, and says where you left off', plain({ getGamesHome: home({ continue: playing }) }), async (page) => {
  await openHome(page)
  await page.click('button', /^Test game Cedar, B, in progress/, { within: ['region', 'B'] })
  await page.find('group', 'Test game Cedar')
  await page.see('Where you left off: 2 hours ago')
  await page.click('link', /Resume$/, { within: ['group', 'Test game Cedar'] })
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player?resume=1&item=303' })
})

scenario('a game running on another device can be continued here', plain({
  listGamesPlaying: { id: 's1', itemId: 301, title: 'Test game Apple', console: 'nes', device: 'Test telly' },
}), async (page) => {
  await openHome(page)
  await page.click('link', 'Continue here', { within: ['region', 'Test game Apple is playing on Test telly'] })
  assert.deepEqual(await page.askedFor('navigate'), { view: 'player?resume=1&item=301' })
})

const nine = ['nes', 'gb', 'snes', 'ps1', 'md', 'gg', 'gbc', 'gba', 'n64'].map((id, i) => ({ ...CONSOLES[0], id, name: `Test console ${i}`, short: `N${i}`, count: 9 - i, totalGames: 9 - i }))
scenario('there is a shelf for each of the eight consoles with the most games', plain({ listGameConsoles: nine, listGames: listGames(nine.map((c, i) => game(500 + i, `Test game n${i}`, c.id))) }), async (page) => {
  await openHome(page)
  await page.until('eight console shelves', async () => (await shelves(page)).filter((s) => /^N\d$/.test(s)).join() === 'N0,N1,N2,N3,N4,N5,N6,N7')
})

// ---- the looks of the shelves

const looks = ['group', 'How games stand on the shelves']
const count = (page, selector) => page.eval(`document.querySelectorAll('.gm-shelf[aria-label="A"] ${selector}').length`)

scenario('games stand on the shelves in cases, as cartridges or as spines, as chosen', plain(), async (page) => {
  await openHome(page)
  await page.until('two cases', async () => (await count(page, '.gm-case')) === 2)
  assert.equal((await page.find('button', 'Cases', { within: looks })).pressed, true)
  assert.equal(await page.eval("document.querySelector('.gm-shelf[aria-label=A] .gm-case').className.includes('kind-box')"), true)

  await page.click('button', 'Cartridges', { within: looks })
  await page.until('two cartridges', async () => (await count(page, '.gm-cart')) === 2 && (await count(page, '.gm-case')) === 0)
  assert.equal((await page.find('button', 'Cartridges', { within: looks })).pressed, true)

  await page.click('button', 'Shelf', { within: looks })
  // The first faces out, the others are spines with their names up them.
  await page.until('a face and a spine', async () => (await count(page, '.gm-faceout')) === 1 && (await count(page, '.gm-spine')) === 1)
  assert.equal(await page.eval("document.querySelector('.gm-shelf[aria-label=A] .gm-spine-title').textContent"), 'Test game Apple')
  // A long shelf of spines is divided at each letter.
  assert.equal(await page.eval("document.querySelector('.gm-shelf[aria-label=\"Test saga\"] .gm-divider').textContent"), 'T')

  // Pressing a spine pulls it out, face on; pressing it again puts it back.
  await page.click('button', /^Test game Apple, A/, { within: ['region', 'A'] })
  await page.until('pulled out', () => page.eval("!!document.querySelector('.gm-shelf[aria-label=A] .gm-faceout.pulled[data-gm-item=\"301\"]')"))
  await page.find('group', 'Test game Apple')
  await page.click('button', /^Test game Apple, A, chosen/, { within: ['region', 'A'] })
  await page.until('put back', async () => (await count(page, '.gm-spine')) === 1)
  await page.none('group', 'Test game Apple')

  await page.click('button', 'Cases', { within: looks })
  await page.until('cases again', async () => (await count(page, '.gm-case')) === 2)
})

scenario('the chosen look stays while the page is open', tv(), async (page) => {
  await closeTip(page)
  await openHome(page)
  await page.click('button', 'Cartridges', { within: looks })
  await page.click('link', 'All of A')
  await page.click('link', 'All consoles')
  await openHome(page)
  assert.equal((await page.find('button', 'Cartridges', { within: looks })).pressed, true)
})

// The covers at the top: one in front, the others turned away either side.
const front = (page) => page.eval("Number(document.querySelector('.gm-flow [data-front]')?.dataset.gmFlow)")
const frontIs = (page, id) => page.until(`game ${id} in front`, async () => (await front(page)) === id)

scenario('the covers at the top have the server’s first in front, which opens its page', plain(), async (page) => {
  await openHome(page)
  // Most interesting in the middle: the server's order is spread either side.
  const order = await page.eval("[...document.querySelectorAll('.gm-flow [data-gm-flow]')].map((b) => Number(b.dataset.gmFlow))")
  assert.deepEqual(order, [303, 301, 302])
  await frontIs(page, 301)
  await page.click('button', /^Test game Apple, A\. 2 of 3\. Open$/)
  await page.called('checkGame', { where: (c) => String(c.path.id) === '301' })
})

scenario('moving along the covers changes the game named below them', plain(), async (page) => {
  await openHome(page)
  await page.eval("document.querySelector('.gm-flow [data-front]').focus()")
  const named = () => page.eval("document.querySelector('.gm-hero-info h2').textContent")
  await page.press('ArrowRight')
  await frontIs(page, 302)
  assert.equal(await named(), 'Test game Birch')
  await page.press('ArrowLeft')
  await frontIs(page, 301)
  await page.press('End')
  await frontIs(page, 302)
  await page.press('Home')
  await frontIs(page, 303)
  assert.equal(await named(), 'Test game Cedar')
  await page.press('ArrowDown')
  await page.until('Play under the focus', () => page.eval("!!document.activeElement.closest('.gm-hero-actions')"))
  await page.eval("document.querySelector('.gm-flow [data-front]').focus()")
  // A cover at the side comes to the front when clicked (a screen reader hears only the front one, so it is found on the page).
  await page.eval("document.querySelector('.gm-flow [data-gm-flow=\"301\"]').click()")
  await frontIs(page, 301)
  assert.equal(await named(), 'Test game Apple')
  await page.click('link', /Play$/, { within: ['region', 'Featured games'] })
  assert.match(JSON.stringify(await page.askedFor('play')), /301/)
})
