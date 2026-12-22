// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Region order (PLAY-633): which version of a game comes first.
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { gamingRoutes } from './fixtures/store.mjs'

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
