// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// One emulator's settings (PLAY-644): the form drawn from the emulator's schema, the three levels, and large schemas.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { LIBRARIES } from './fixtures/common.mjs'
import { everyView } from './fixtures/views.mjs'
import { emulator, emulatorRoutes, gamingRoutes, INSTALLED } from './fixtures/store.mjs'

const f = (key, kind, label, def, more = {}) => ({ key, kind, label, default: def, scope: 'user', ...more })
const SCHEMA = [
  f('video.scale', 'choice', 'Picture size', '1', { choices: [{ value: '1', label: 'As drawn' }, { value: '2', label: 'Twice' }] }),
  f('video.vsync', 'toggle', 'Wait for the screen', true),
  f('sound.volume', 'number', 'Loudness', 80, { min: 0, max: 100 }),
  f('net.name', 'text', 'Name on the network', 'player'),
  f('core.threads', 'number', 'Processor threads', 4, { scope: 'admin', help: 'For everyone.' }),
  f('card.use', 'map', 'Use each card', null, { mapOf: 'toggle', mapKeys: [{ value: 'a', label: 'Card A' }, { value: 'b', label: 'Card B' }] }),
]
const view = (schema = SCHEMA, more = {}) => ({ emulator: 'testemu', name: 'Test emulator', schema, admin: {}, user: {}, game: {}, effective: Object.fromEntries(schema.map((x) => [x.key, x.default])), canAdmin: true, ...more })
const installed = { listDockerEmulators: [emulator({ installed: INSTALLED, runnable: true })] }
const open = (routes = {}) => () => ({ view: 'store', params: { section: 'emulators' }, routes: { ...gamingRoutes(), ...emulatorRoutes(installed), getDockerEmulatorSettings: view(), ...routes } })
const saved = (state) => ({ body }) => view(SCHEMA, { [body.scope]: Object.fromEntries(Object.entries(body.values).filter(([, v]) => v !== null)), ...state })
const puts = (page) => page.calls.filter((c) => c.op === 'putDockerEmulatorSettings')

scenario('every kind of setting is drawn, and only what changed is saved for everyone', open({ putDockerEmulatorSettings: saved() }), async (page) => {
  await page.click('button', 'Test emulator settings')
  await page.see('Where Test emulator starts for everyone on this server.')
  assert.equal((await page.find('button', 'Save')).disabled, true)
  await page.choose('Picture size', 'Twice')
  await page.click('switch', 'Wait for the screen')
  await page.type('spinbutton', 'Loudness', '55')
  await page.type('textbox', 'Name on the network', 'den')
  await page.type('spinbutton', 'Processor threads', '8')
  await page.click('switch', 'Use each card: Card B')
  await page.click('button', 'Save')
  const c = await page.called('putDockerEmulatorSettings')
  assert.deepEqual([c.path, c.body], [{ id: 'testemu' }, { scope: 'admin', values: { 'video.scale': '2', 'video.vsync': false, 'sound.volume': 55, 'net.name': 'den', 'core.threads': 8, 'card.use': { b: true } } }])
  assert.equal((await page.askedFor('notify')).text, 'Saved')
  await page.none('dialog', 'Test emulator settings')
})

scenario('a value that was set goes back to the default with null, and Cancel saves nothing', open({
  getDockerEmulatorSettings: view(SCHEMA, { admin: { 'sound.volume': 30 } }), putDockerEmulatorSettings: saved(),
}), async (page) => {
  await page.click('button', 'Test emulator settings')
  await page.type('spinbutton', 'Loudness', '40')
  await page.click('button', 'Cancel', { within: ['dialog', 'Test emulator settings'] })
  assert.equal(puts(page).length, 0)
  await page.click('button', 'Test emulator settings')
  await page.click('button', 'Use the default for Loudness')
  await page.click('button', 'Save')
  assert.deepEqual((await page.called('putDockerEmulatorSettings')).body, { scope: 'admin', values: { 'sound.volume': null } })
})

scenario('a refused setting keeps the dialog open and says why', open({ putDockerEmulatorSettings: () => problem(400, 'bad-setting', 'Loudness is from 0 to 100.') }), async (page) => {
  await page.click('button', 'Test emulator settings')
  await page.type('spinbutton', 'Loudness', '500')
  await page.click('button', 'Save')
  await page.see('Loudness is from 0 to 100.')
  await page.find('dialog', 'Test emulator settings')
})

const many = Array.from({ length: 30 }, (_, i) => f(`s${i}`, 'toggle', `Setting number ${i}`, false, { group: i < 15 ? 'Picture' : 'Sound', advanced: i >= 25 }))

scenario('a long list is grouped, searched, and hides the advanced ones until asked', open({ getDockerEmulatorSettings: view(many) }), async (page) => {
  await page.click('button', 'Test emulator settings')
  await page.see('25 settings in 2 sections')
  await page.none('switch', 'Setting number 0')
  await page.click('button', /^Picture/)
  await page.find('switch', 'Setting number 0')
  await page.click('switch', 'Show advanced settings')
  await page.see('30 settings in 2 sections')
  await page.type('searchbox', 'Find a setting', 'number 27')
  await page.see('1 setting matches')
  await page.find('switch', 'Setting number 27')
  await page.type('searchbox', 'Find a setting', 'nothing like this')
  await page.see('No setting matches that.')
})

// From a game's page, a person's own settings, and an administrator's may only be read.
const game = (admin, routes) => () => {
  const base = everyView('games')
  return { ...base, admin, params: { game: '301' }, routes: {
    ...base.routes, listGameLibraries: LIBRARIES, listGameEmulators: { emulators: [{ id: 'testemu', name: 'Test emulator', version: '2.0', stream: 'pipe', ready: true }] },
    listGameSaves: [], checkGame: {}, getGameMetadata: { art: [], scores: [], ages: [], credits: [] }, getGameMeta: { note: '', favourite: false }, getItemAchievements: {}, ...routes } }
}

scenario('a person’s own settings are saved for all their games or for one game, and the rest are only shown', game(false, {
  getDockerEmulatorSettings: view(SCHEMA, { canAdmin: false, admin: { 'core.threads': 6 }, effective: { ...view().effective, 'core.threads': 6 } }),
  putDockerEmulatorSettings: saved({ canAdmin: false }),
}), async (page) => {
  await page.click('button', 'Test emulator settings')
  assert.deepEqual((await page.called('getDockerEmulatorSettings')).query, { game: '301' })
  await page.see('Set by an administrator, for everyone')
  assert.equal((await page.find('spinbutton', 'Processor threads')).disabled, true)
  await page.none('radio', 'Everyone')
  await page.type('spinbutton', 'Loudness', '20')
  await page.click('radio', 'This game')
  await page.choose('Picture size', 'Twice')
  await page.click('button', 'Save')
  await page.called('putDockerEmulatorSettings', { nth: 1 })
  assert.deepEqual(puts(page).map((c) => c.body), [{ scope: 'user', values: { 'sound.volume': 20 } }, { scope: 'game', game: 301, values: { 'video.scale': '2' } }])
})
