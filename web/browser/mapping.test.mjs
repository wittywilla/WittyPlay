// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The mapping view: choosing buttons by pressing them, and the touch layout.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { controllerStore } from './fixtures/admin.mjs'
import { everyView } from './fixtures/views.mjs'

function world({ seed = [], params, more = {} } = {}) {
  const store = controllerStore(seed)
  return { view: 'mapping', params, routes: { ...everyView('mapping').routes, ...store.routes, ...more } }
}

const calls = (page, op) => page.calls.filter((c) => c.op === op)
const ready = (page) => page.see('A buttons')
const row = (page, name) => page.eval(`[...document.querySelectorAll('.wsc-row')].find((li) => li.querySelector('.wsc-row-name').textContent.trim() === ${JSON.stringify(name)}).querySelector('.wsc-row-src').innerText.trim()`)

scenario('the keyboard’s keys are listed for the console, and another console can be chosen', () => world(), async (page) => {
  await ready(page)
  assert.deepEqual((await page.called('getConsoleControls')).path, { console: 'nes' })
  await page.see('The standard layout.')
  for (const t of ['D-pad up', 'D-pad down', 'A', 'B', 'Start']) await row(page, t)
  await page.click('button', 'B', { within: ['group', 'Which console'] })
  await page.called('getConsoleControls', { where: (c) => c.path.console === 'gb' })
  await page.see('B buttons')
})

scenario('opened for a console, that console is shown', () => world({ params: { item: 'gb' } }), async (page) => {
  await page.see('B buttons')
  assert.equal((await page.called('getConsoleControls')).path.console, 'gb')
})

scenario('the first key changed makes a profile, later ones change it, and Reset puts all back', () => world(), async (page) => {
  await ready(page)
  await page.click('button', 'Change A')
  await page.see('Press a key…')
  await page.press('q')
  const made = await page.called('createGameProfile')
  assert.deepEqual(made.body, { name: 'Keyboard · A', kind: 'keyboard', controller: 'keyboard', console: 'nes', raw: false, active: true, map: {}, keys: { 8: 'KeyQ' }, options: {} })
  await page.gone('Press a key…')
  await page.see('A is now Q')
  await page.until('the row to say Q', async () => (await row(page, 'A')) === 'Q')
  await page.click('button', 'Change B')
  await page.press('w')
  const put = await page.called('putGameProfile')
  assert.deepEqual(put.body.keys, { 8: 'KeyQ', 0: 'KeyW' })
  assert.equal(put.path.id, '100')
  await page.click('button', 'Put A back')
  assert.deepEqual((await page.called('putGameProfile', { nth: 1 })).body.keys, { 0: 'KeyW' })
  await page.click('button', 'Reset')
  await page.see('Press Reset again')
  assert.equal(calls(page, 'putGameProfile').length, 2)
  await page.click('button', 'Reset, really')
  const reset = await page.called('putGameProfile', { nth: 2 })
  assert.deepEqual([reset.body.keys, reset.body.map, reset.body.options], [{}, {}, {}])
})

scenario('Escape while waiting for a key changes nothing and does not leave the page', () => world(), async (page) => {
  await ready(page)
  await page.click('button', 'Change A')
  await page.see('Press a key…')
  await page.press('Escape')
  await page.gone('Press a key…')
  await page.see('Nothing changed')
  assert.equal(calls(page, 'createGameProfile').length, 0)
  assert.equal(page.asked.filter((a) => a.method === 'close').length, 0)
})

scenario('Set them all walks every button in turn', () => world(), async (page) => {
  await ready(page)
  await page.click('button', 'Set them all')
  for (const [button, key] of [['D-pad up', '1'], ['D-pad down', '2'], ['A', '3'], ['B', '4'], ['Start', '5']]) {
    await page.until(`to be asked for ${button}`, () => page.eval(`document.querySelector('.wsc-row.listening .wsc-row-name')?.firstChild.textContent === ${JSON.stringify(button)}`))
    await page.press(key)
  }
  await page.gone('Press a key…')
  await page.until('all five to be kept', async () => Object.keys((calls(page, 'putGameProfile').at(-1)?.body.keys) ?? {}).length === 5)
  assert.deepEqual(calls(page, 'putGameProfile').at(-1).body.keys, { 4: 'Digit1', 5: 'Digit2', 8: 'Digit3', 0: 'Digit4', 3: 'Digit5' })
  assert.equal(calls(page, 'createGameProfile').length, 1)
})

scenario('the touch layout is edited on screen and saved for this shape of screen', () => world(), async (page) => {
  await ready(page)
  await page.click('button', /Touch controls/)
  await page.see('Saved for screens of this shape and this console.')
  await page.click('checkbox', 'B')
  await page.click('button', 'Save')
  const put = await page.called('putConsoleControls')
  assert.deepEqual(put.path, { console: 'nes' })
  assert.equal(put.body.kind, 'layout')
  assert.match(put.body.key, /^(phone|tablet)-(portrait|landscape)$|^desktop$/)
  assert.ok(put.body.key.length > 0)
  assert.equal(put.body.data.controls.b.hidden, true)
  assert.ok(!put.body.data.controls.a.hidden)
  await ready(page)
})

scenario('Cancel and Escape leave the touch layout as it was', () => world(), async (page) => {
  await ready(page)
  await page.click('button', /Touch controls/)
  await page.click('button', 'Cancel')
  await ready(page)
  await page.click('button', /Touch controls/)
  await page.see('Saved for screens of this shape and this console.')
  await page.press('Escape')
  await page.gone('Saved for screens of this shape and this console.')
  assert.equal(calls(page, 'putConsoleControls').length, 0)
  assert.equal(page.asked.filter((a) => a.method === 'close').length, 0)
})

scenario('a change that cannot be saved is said', () => world({ more: { createGameProfile: problem(500, 'PLAY500', 'It could not be kept.') } }), async (page) => {
  await ready(page)
  await page.click('button', 'Change A')
  await page.press('q')
  await page.see('It could not be kept.')
})

scenario('Done closes the view', () => world(), async (page) => {
  await ready(page)
  await page.click('button', 'Done')
  await page.askedFor('close')
})
scenario('who plays as who is here; the list of profiles and the background are the app’s own pages', () => world({ params: { item: 'nes' } }), async (page) => {
  await ready(page)
  await page.click('tab', 'Players')
  for (const tab of ['Profiles', 'Background']) await page.none('tab', tab)
  await page.click('tab', 'Buttons')
  await page.click('button', /^Standard/)
  await page.click('menuitem', 'New, copy, rename, import…')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'wittyplay-profiles' })
})
