// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// WittyPlay's games library pages (/wittyplay/library and /wittyplay/library/:id), used as a person would.
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { everyView } from './fixtures/views.mjs'
import { CONSOLES, GAMES, LIBRARIES, chooseGame, closeTip, drawn, game, gamePage, listGames, routes } from './fixtures/library.mjs'

const at = (path, more = {}, extra = {}) => () => ({ view: 'games', params: { path }, routes: routes(more), ...extra })
const rowNames = (page) => page.eval("[...document.querySelectorAll('.wpl-row h2')].map((h) => h.textContent)")
const listCall = (page, where) => page.called('listGames', { where: (c) => where(c.query) })

scenario('the library shows a row for every console with games, most games first', at('/wittyplay/library'), async (page) => {
  await closeTip(page)
  await page.find('heading', 'Test games')
  await page.until('the games counted', async () => (await page.eval("document.querySelector('.wpl-head .wpl-count')?.getAttribute('aria-label')")) === '6 games')
  await page.until('the rows', async () => (await rowNames(page)).join() === 'A2,B2,C1,D1')
  // Within a row, the best rated first, as the server is asked for them.
  await drawn(page, 'link', ['region', /^A/], ['Test game Birch', 'Test game Apple'])
  await drawn(page, 'link', ['region', /^B/], ['Test game Dune', 'Test game Cedar'])
  assert.deepEqual((await listCall(page, (q) => q.console === 'nes')).query, { library: '7', console: 'nes', sort: 'rating', limit: '24' })
  assert.equal((await page.called('listGameConsoles', { where: (c) => c.query.library })).query.library, '7')
  // Consoles with no games in this library have no row.
  assert.equal(page.calls.some((c) => c.op === 'listGames' && ['md', 'gg'].includes(c.query.console)), false)
})

scenario('the library has the tabs of the page, and All games is the one chosen', at('/wittyplay/library'), async (page) => {
  await closeTip(page)
  const tabs = await page.until('the tabs', async () => { const t = await page.all('link', undefined, { within: ['navigation', 'Views'] }); return t.length ? t : null })
  assert.deepEqual(tabs.map((t) => t.name), ['Recent', 'Consoles', 'All games', 'Classics', 'Together', 'Memories', 'Discover'])
  assert.equal(await page.eval("document.querySelector('nav[aria-label=Views] [aria-current=page]').textContent"), 'All games')
  await page.click('link', 'Classics', { within: ['navigation', 'Views'] })
  assert.match(JSON.stringify(await page.askedFor('navigate')), /tab=classics/)
  await page.click('link', 'Consoles', { within: ['navigation', 'Views'] })
  await page.find('heading', 'Consoles with games')
})

scenario('All shows every game of a console by title, and Back returns to every console', at('/wittyplay/library'), async (page) => {
  await closeTip(page)
  await page.click('button', 'All', { within: ['region', /^B/] })
  await page.find('heading', 'Test console B')
  await page.see('2 games')
  assert.deepEqual((await listCall(page, (q) => q.sort === 'title')).query, { library: '7', sort: 'title', console: 'gb', limit: '60', offset: '0' })
  await page.until('the grid by title', async () => (await page.eval("[...document.querySelectorAll('.wpl-grid .wpl-game-name')].map((n) => n.textContent).join()")) === 'Test game Cedar,Test game Dune')
  await page.click('button', 'Back to every console')
  await page.until('the rows again', async () => (await rowNames(page)).join() === 'A2,B2,C1,D1')
  await page.none('button', 'Back to every console')
})

scenario('a console in the address opens its own games', at('/wittyplay/library/7?console=nes'), async (page) => {
  await closeTip(page)
  await page.find('heading', 'Test console A')
  await page.see('2 games')
  await listCall(page, (q) => q.console === 'nes' && q.library === '7' && q.sort === 'title')
  await page.find('searchbox', 'Search these games')
  assert.equal(await page.eval("document.querySelector('.wpl-search input').placeholder"), 'Search A games')
  await page.click('button', 'Back to every console')
  await page.find('heading', 'Test games')
})

scenario('a games library by id opens that library, not the first', at('/wittyplay/library/8', {
  listGameLibraries: [...LIBRARIES, { ...LIBRARIES[0], id: 8, name: 'Test shelf two' }],
}), async (page) => {
  await closeTip(page)
  await page.find('heading', 'Test shelf two')
  await listCall(page, (q) => q.library === '8')
  assert.equal(page.calls.some((c) => c.op === 'listGames' && c.query.library === '7'), false)
})

scenario('with no games library the page says so', at('/wittyplay/library', { listGameLibraries: [] }), async (page) => {
  await closeTip(page)
  await page.see('No games library here yet.')
})

scenario('typing searches every game, and clearing it shows the rows again', at('/wittyplay/library'), async (page) => {
  await closeTip(page)
  await page.type('searchbox', 'Search these games', 'birch')
  await page.see('1 game')
  assert.deepEqual((await listCall(page, (q) => q.q)).query, { library: '7', sort: 'title', q: 'birch', limit: '60', offset: '0' })
  await page.find('link', /Test game Birch/)
  await page.none('link', /Test game Apple/)
  await page.type('searchbox', 'Search these games', 'zzz')
  await page.see('Nothing here matches “zzz”.')
  await page.type('searchbox', 'Search these games', '')
  await page.until('the rows again', async () => (await rowNames(page)).join() === 'A2,B2,C1,D1')
})

scenario('a search inside a console keeps to that console', at('/wittyplay/library/7?console=gb'), async (page) => {
  await closeTip(page)
  await page.type('searchbox', 'Search these games', 'dune')
  await page.see('1 game')
  assert.deepEqual((await listCall(page, (q) => q.q)).query, { library: '7', sort: 'title', console: 'gb', q: 'dune', limit: '60', offset: '0' })
})

scenario('the layout and size switches change how a console’s games are drawn', at('/wittyplay/library/7?console=nes'), async (page) => {
  await closeTip(page)
  const layout = ['group', 'Layout']
  assert.deepEqual((await page.until('the switch', async () => { const b = await page.all('button', undefined, { within: layout }); return b.length ? b : null })).map((b) => b.name), ['Grid', 'List'])
  await page.click('button', 'List', { within: layout })
  await page.until('a list', () => page.eval("!!document.querySelector('.wpl-grid.layout-list')"))
  await page.click('button', 'Grid', { within: layout })
  await page.until('a grid', () => page.eval("!!document.querySelector('.wpl-grid.layout-grid')"))
  await page.click('button', 'Large', { within: ['group', 'Game size'] })
  await page.until('bigger games', () => page.eval("document.querySelector('.wplay').dataset.tiles === 'large'"))
})

scenario('more games come as the grid is scrolled', at('/wittyplay/library/7?console=nes', {
  listGames: listGames(Array.from({ length: 70 }, (_, i) => game(400 + i, `Test game ${String(i).padStart(3, '0')}`, 'nes'))),
}), async (page) => {
  await closeTip(page)
  await page.see('70 games')
  await page.until('the end of the list in view', async () => {
    await page.eval("document.querySelector('.wpl-grid').lastElementChild.scrollIntoView()")
    return page.calls.some((c) => c.op === 'listGames' && c.query.offset === '60')
  })
  await page.until('all 70', async () => (await page.eval("document.querySelectorAll('.wpl-grid .wpl-game').length")) === 70)
})

scenario('the details panel shows the chosen game, and its Play asks the host to play it', () => ({
  view: 'games', params: { path: '/wittyplay/library' }, routes: { ...everyView('games').routes, ...routes() },
}), async (page) => {
  await closeTip(page)
  await chooseGame(page, 'Test game Dune, 2001')
  const panel = ['complementary', 'Test game Dune: details']
  await page.find('link', /Details$/, { within: panel })
  await page.click('link', /Play$/, { within: panel })
  assert.match(JSON.stringify(await page.askedFor('play')), /304/)
})

scenario('a second click on the chosen game opens its page, and so does a first when the panel is off', () => ({
  view: 'games', params: { path: '/wittyplay/library' }, routes: {
    ...everyView('games').routes, ...routes(),
    ...gamePage,
  },
}), async (page) => {
  await closeTip(page)
  await page.click('button', 'Details panel')
  await page.until('no panel', () => page.eval("!document.querySelector('.wpl-panel')"))
  assert.equal((await page.find('button', 'Details panel')).pressed, false)
  await page.click('link', 'Test game Dune, 2001')
  await page.called('checkGame', { where: (c) => String(c.path.id) === '304' })
})

scenario('Scan asks the server to scan the library and reads it again', at('/wittyplay/library', { startGamesLibraryScan: {} }), async (page) => {
  await closeTip(page)
  await page.click('button', 'Scan')
  await page.find('button', 'Looking…')
  assert.deepEqual((await page.called('startGamesLibraryScan')).path, { id: '7' })
  await page.called('listGameConsoles', { nth: 1, where: (c) => c.query.library })
  await page.find('button', 'Scan')
})

scenario('Refresh game details asks first, then looks every game of the library up again', at('/wittyplay/library', {
  getLibraryRefresh: { games: 6, waiting: 0, later: 0, pictures: 0, running: false, native: 0, english: 0, logos: 0, since: 0 },
  refreshLibraryDetails: { started: true, games: 6 },
}), async (page) => {
  await closeTip(page)
  await page.click('button', /Refresh game details$/)
  await page.find('alertdialog', 'Refresh every game’s details?')
  await page.click('button', 'Refresh game details', { within: ['alertdialog', 'Refresh every game’s details?'] })
  assert.deepEqual((await page.called('refreshLibraryDetails')).path, { id: '7' })
  assert.match(JSON.stringify(await page.askedFor('notify')), /Looking up 6 games again/)
})

const none = CONSOLES.map((c) => ({ ...c, count: 0, totalGames: 0 }))
for (const [name, scan, admin, words] of [
  ['waiting behind another library', { scanning: true, progress: { phase: 'waiting' } }, true, 'Waiting to be scanned. Another library is being scanned first'],
  ['being scanned', { scanning: true, progress: { phase: 'files' } }, true, 'Scanning… Games appear as they are found.'],
  ['scanned and empty, for an administrator', { scanning: false }, true, 'No games found in this library yet. Scan to look through its folders.'],
  ['scanned and empty, for anyone else', { scanning: false }, false, 'No games found in this library yet.'],
]) {
  scenario(`an empty library that is ${name} says so`, at('/wittyplay/library', { listGameConsoles: none, getGamesLibraryScan: scan }, { admin }), async (page) => {
    await closeTip(page)
    await page.see(words)
    if (!admin) {
      await page.gone('Scan to look through its folders.')
      await page.none('button', 'Scan')
      await page.none('button', /Refresh game details/)
    }
  })
}
