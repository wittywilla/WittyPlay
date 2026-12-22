// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Region order (PLAY-633): which version of a game comes first, on the server and in one library (PLAY-561).
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { gamingRoutes, libraryRegionRoutes } from './fixtures/store.mjs'

const NAMES = ['USA and Canada', 'Europe', 'Australia', 'Japan', 'Korea, China and the rest of Asia', 'Brazil']
const open = (settings = {}, section = 'region-order', more = {}) => () => ({ view: 'store', params: { section }, routes: gamingRoutes({ settings }), ...more })
const order = (page) => page.eval("[...document.querySelectorAll('.ro-name')].map((n) => n.textContent)")
const puts = (page) => page.calls.filter((c) => c.op === 'putGamingSettings').map((c) => c.body)

scenario('the six regions are listed in order, with the ends unable to move further', open(), async (page) => {
  await page.see('Which version comes first')
  assert.deepEqual(await order(page), NAMES)
  assert.equal((await page.find('button', 'Move USA and Canada up')).disabled, true)
  assert.equal((await page.find('button', 'Move Brazil down')).disabled, true)
  assert.equal((await page.find('button', 'Move Europe up')).disabled ?? false, false)
  await page.settled()
  assert.deepEqual(puts(page), [], 'looking saves nothing')
})

scenario('a saved order is shown, with what it leaves out at the end', open({ gamingRegionOrder: 'japan,europe,nowhere,japan' }), async (page) => {
  await page.see('Which version comes first')
  assert.deepEqual(await order(page), ['Japan', 'Europe', 'USA and Canada', 'Australia', 'Korea, China and the rest of Asia', 'Brazil'])
})

scenario('several moves are saved once, after they stop, and each is said aloud', open(), async (page) => {
  await page.click('button', 'Move Japan up')
  await page.click('button', 'Move Japan up')
  await page.click('button', 'Move Japan up')
  await page.until('it said aloud', async () => (await page.eval("document.querySelector('.sr-only[role=status]').textContent")) === 'Japan moved to number 1 of 6.')
  await page.click('button', 'Move Brazil up')
  await page.called('putGamingSettings')
  await page.settled()
  assert.deepEqual(puts(page), [{ gamingRegionOrder: 'japan,usa,europe,australia,brazil,asia' }])
  assert.deepEqual(await order(page), ['Japan', 'USA and Canada', 'Europe', 'Australia', 'Brazil', 'Korea, China and the rest of Asia'])
})

scenario('a move to the end keeps the keyboard on the row', open(), async (page) => {
  await page.click('button', 'Move Europe up')
  await page.until('the focus on the button that still works', () => page.eval("document.activeElement.getAttribute('aria-label') === 'Move Europe down'"))
  await page.press('Enter')
  assert.deepEqual(await order(page), NAMES)
  await page.called('putGamingSettings')
})

scenario('a move is saved when the page is left at once', open(), async (page) => {
  await page.click('button', 'Move Brazil up')
  await page.click('tab', 'What this server plays')
  assert.deepEqual((await page.called('putGamingSettings')).body, { gamingRegionOrder: 'usa,europe,australia,japan,brazil,asia' })
})

scenario('the same list in Consoles & cores saves the same setting', open({}, 'gaming'), async (page) => {
  await page.click('button', 'Move Europe down')
  assert.deepEqual((await page.called('putGamingSettings')).body, { gamingRegionOrder: 'usa,australia,europe,japan,asia,brazil' })
})

scenario('someone who is not an administrator is given what this server plays instead', open({}, 'region-order', { admin: false }), async (page) => {
  await page.see('What this server plays')
  await page.gone('Which version comes first')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'getGamingSettings').length, 0)
})

const forLibraries = (own, server) => () => ({
  view: 'store', params: { section: 'region-order' },
  routes: { ...gamingRoutes({ settings: { gamingRegionOrder: server.join(',') } }), listGameLibraries: [{ id: 7, name: 'Games', type: 'games' }, { id: 8, name: 'Imports', type: 'games' }], ...libraryRegionRoutes(own, server) },
})
const own = (page) => page.calls.filter((c) => c.op === 'putLibraryRegionOrder').map((c) => [c.path.id, c.body.order])

scenario('a library goes by the server’s order until it is given its own, which starts as the server’s', forLibraries({}, ['europe', 'japan']), async (page) => {
  await page.choose('For', 'Imports')
  assert.equal((await page.find('switch', 'Use the server’s order')).checked, true)
  assert.deepEqual(await order(page), [], 'there is nothing to put in order')
  await page.see('Europe, Japan, USA and Canada, Australia, Korea, China and the rest of Asia, Brazil')
  // By keyboard, as every control here can be used.
  await page.eval("document.querySelector('[role=switch]').focus()")
  await page.press('Enter')
  await page.find('button', 'Move Japan up')
  assert.deepEqual(own(page), [['8', ['europe', 'japan', 'usa', 'australia', 'asia', 'brazil']]])
  await page.click('button', 'Move Japan up')
  await page.until('the move to be saved', () => own(page).length === 2)
  assert.deepEqual(own(page)[1], ['8', ['japan', 'europe', 'usa', 'australia', 'asia', 'brazil']])
  assert.deepEqual(puts(page), [], 'the server’s order is left alone')

  // The other library still goes by the server's, whose own list is as it was.
  await page.choose('For', 'Games')
  assert.equal((await page.find('switch', 'Use the server’s order')).checked, true)
  await page.choose('For', 'Every games library')
  assert.deepEqual((await order(page)).slice(0, 2), ['Europe', 'Japan'])
})

scenario('a library with its own order can go back to the server’s', forLibraries({ 8: ['japan', 'usa'] }, []), async (page) => {
  await page.choose('For', 'Imports')
  await page.find('button', 'Move Japan down')
  assert.deepEqual((await order(page)).slice(0, 3), ['Japan', 'USA and Canada', 'Europe'])
  await page.click('switch', 'Use the server’s order')
  await page.none('button', 'Move Japan down')
  assert.deepEqual(own(page), [['8', null]])
})
