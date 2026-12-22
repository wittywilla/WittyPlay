// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The controllers view: mapping buttons to keys, profiles, players, the touch layout and a background picture.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { controllerStore, PNG } from './fixtures/admin.mjs'
import { everyView } from './fixtures/views.mjs'

const profile = (id, name, more = {}) => ({ id, name, kind: 'keyboard', controller: 'keyboard', console: 'nes', active: false, raw: false, map: {}, keys: {}, ...more })

function world({ seed = [], params, more = {} } = {}) {
  const store = controllerStore(seed)
  return { view: 'controllers', params, routes: { ...everyView('controllers').routes, ...store.routes, ...more } }
}

const calls = (page, op) => page.calls.filter((c) => c.op === op)
const ready = (page) => page.see('A buttons')
const row = (page, name) => page.eval(`[...document.querySelectorAll('.wsc-row')].find((li) => li.querySelector('.wsc-row-name').textContent.trim() === ${JSON.stringify(name)}).querySelector('.wsc-row-src').innerText.trim()`)
const listTab = (page) => page.click('tab', 'Profiles')
const names = (page) => page.eval("[...document.querySelectorAll('.wsc-profile-text b')].map((b) => b.textContent)")

scenario('the keyboard’s keys are listed for the console, and another console can be chosen', () => world(), async (page) => {
  await ready(page)
  assert.deepEqual((await page.called('getConsoleControls')).path, { console: 'nes' })
  await page.see('The standard layout.')
  for (const t of ['D-pad up', 'D-pad down', 'A', 'B', 'Start']) await row(page, t)
  await page.click('button', 'B', { within: ['group', 'Which console'] })
  await page.called('getConsoleControls', { where: (c) => c.path.console === 'gb' })
  await page.see('B buttons')
})

scenario('opened for a console, that console is shown', () => world({ params: { console: 'gb' } }), async (page) => {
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

scenario('a profile is made, renamed, copied, taken into use and deleted', () => world(), async (page) => {
  await ready(page)
  await listTab(page)
  await page.see('No profiles yet.')
  await page.click('button', 'New profile')
  const made = await page.called('createGameProfile')
  assert.deepEqual([made.body.name, made.body.active], ['Keyboard · A', true])
  await page.see('New profile made')
  await page.click('button', 'Rename')
  await page.type('textbox', 'Name', '  Mine  ')
  await page.press('Enter')
  assert.equal((await page.called('putGameProfile')).body.name, 'Mine')
  await page.until('the new name', async () => (await names(page))[0] === 'Mine')
  await page.click('button', 'Rename')
  await page.type('textbox', 'Name', 'Still mine')
  await page.click('button', 'Save')
  assert.equal((await page.called('putGameProfile', { nth: 1 })).body.name, 'Still mine')
  await page.until('the newer name', async () => (await names(page))[0] === 'Still mine')
  await page.click('button', 'Copy')
  assert.deepEqual((await page.called('copyGameProfile')).path, { id: '100' })
  await page.until('two', async () => (await names(page)).length === 2)
  await page.click('switch', 'In use', { nth: 0 })
  const use = await page.called('setActiveGameProfile')
  assert.deepEqual([use.path, use.body], [{ id: '101' }, { active: true }])
  await page.see('Using “Still mine copy”')
  await page.click('button', 'Delete', { nth: 0 })
  await page.see('Press Delete again to remove “Still mine copy”')
  assert.equal(calls(page, 'deleteGameProfile').length, 0)
  await page.click('button', 'Delete, really')
  assert.deepEqual((await page.called('deleteGameProfile')).path, { id: '101' })
  await page.until('one', async () => (await names(page)).join() === 'Still mine')
})

scenario('one profile, or all of them, is saved to a file', () => world({ seed: [profile(1, 'First'), profile(2, 'Second')] }), async (page) => {
  await ready(page)
  await listTab(page)
  await page.click('button', 'Export', { nth: 0 })
  const one = await page.askedFor('save')
  assert.equal(one.name, 'wittyplay-controller-profiles.json')
  assert.deepEqual(JSON.parse(one.text ?? one.data).profiles.map((p) => p.name), ['First'])
  await page.click('button', 'Export all')
  const all = JSON.parse((await page.askedFor('save', { nth: 1 })).text ?? (await page.askedFor('save', { nth: 1 })).data)
  assert.equal(all.format, 'wittyplay-controller-profiles')
  assert.deepEqual(all.profiles.map((p) => p.name), ['First', 'Second'])
})

scenario('a file of profiles is imported, and what was not added is said', () => world(), async (page) => {
  await ready(page)
  await listTab(page)
  const text = JSON.stringify({ format: 'wittyplay-controller-profiles', version: 1, profiles: [] })
  await page.chooseFile('input[aria-label="Import a profile file"]', 'mine.json', text, 'application/json')
  const c = await page.called('importGameProfiles')
  assert.equal(c.body.file.text, text)
  await page.see('Added 1 profile')
  await page.see('“Broken one” wasn’t added: no such console.')
  await page.see('now applies to the whole console')
})

scenario('players are seated, and a taken seat is swapped', () => world(), async (page) => {
  await ready(page)
  await page.click('tab', 'Players')
  await page.see('Who plays as who')
  await page.click('radio', 'Player 2', { within: ['radiogroup', 'Keyboard: which player'] })
  await page.until('the keyboard to be player 2', () => page.eval("document.querySelector('[aria-label=\"Keyboard: which player\"] [aria-checked=true]').textContent === '2'"))
})

scenario('the touch layout is edited on screen and saved for this device', () => world(), async (page) => {
  await ready(page)
  await page.click('button', /Touch controls/)
  await page.see('Saved for this device and this console.')
  await page.click('checkbox', 'B')
  await page.click('button', 'Save')
  const put = await page.called('putConsoleControls')
  assert.deepEqual(put.path, { console: 'nes' })
  assert.equal(put.body.kind, 'touch')
  assert.ok(['portrait', 'landscape'].includes(put.body.orientation))
  assert.ok(put.body.key.length > 0)
  assert.equal(put.body.data.b.hidden, true)
  assert.ok(!put.body.data.a.hidden)
  await ready(page)
})

scenario('Cancel and Escape leave the touch layout as it was', () => world(), async (page) => {
  await ready(page)
  await page.click('button', /Touch controls/)
  await page.click('button', 'Cancel')
  await ready(page)
  await page.click('button', /Touch controls/)
  await page.see('Saved for this device and this console.')
  await page.press('Escape')
  await page.gone('Saved for this device and this console.')
  assert.equal(calls(page, 'putConsoleControls').length, 0)
  assert.equal(page.asked.filter((a) => a.method === 'close').length, 0)
})

scenario('a background picture is added, placed, dimmed and removed', () => world(), async (page) => {
  await ready(page)
  await page.click('tab', 'Background')
  await page.see('Your own background')
  await page.chooseFile('input[aria-label="Choose a picture"]', 'sky.png', 'not-really-a-png', 'image/png')
  assert.equal((await page.called('putGameBackgroundImage')).body.file.type, 'image/png')
  await page.see('Picture added')
  await page.called('getGameBackgroundImage')
  await page.until('the picture to be drawn', () => page.eval("!!document.querySelector('.wps-bg')?.naturalWidth"))
  await page.click('switch', /^Fill the whole area/)
  // Which picture it is isn't sent: the server says that.
  assert.deepEqual((await page.called('putGameBackground')).body, { fit: 'contain', x: 50, y: 50, dim: 50 })
  await page.click('button', 'More left to right')
  await page.click('button', 'Less top to bottom')
  await page.click('button', 'More dimming')
  await page.until('the placing to be kept', async () => {
    const b = calls(page, 'putGameBackground').at(-1).body
    return b.x === 60 && b.y === 40 && b.dim === 60
  })
  await page.click('button', 'Remove it')
  await page.called('deleteGameBackground')
  await page.see('Picture removed')
  await page.see('Choose a picture…')
})

scenario('a picture of the wrong kind is refused before it is sent', () => world(), async (page) => {
  await ready(page)
  await page.click('tab', 'Background')
  await page.chooseFile('input[aria-label="Choose a picture"]', 'a.gif', 'gif', 'image/gif')
  await page.see('Use a PNG, JPEG or WebP picture')
  assert.equal(calls(page, 'putGameBackgroundImage').length, 0)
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
