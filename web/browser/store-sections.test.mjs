// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Settings sections (PLAY-617, 618, 619) as far as a view goes. The Settings hub and a module's options page are the host's
// (witty.json extends.menus and settingsPages, settings.json): here, the menu entries that lead to the views, each section
// the Cores & emulators view opens at, and the links in views that hand back to the host's Settings.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { scenario } from './driver.mjs'
import { everyView } from './fixtures/views.mjs'
import { gamingRoutes } from './fixtures/store.mjs'

const manifest = JSON.parse(readFileSync(new URL('../../witty.json', import.meta.url), 'utf8'))

test('the menu entries lead to views, and only the server’s own are for administrators', () => {
  const menus = manifest.extends.menus.map((m) => [m.menu, m.label, m.run.view, !!m.admin])
  assert.deepEqual(menus, [['admin', 'Games & emulators', 'store', true], ['admin', 'Game metadata', 'metadata', true], ['account', 'My game settings', 'preferences', false]])
  for (const m of menus) assert.ok(manifest.views[m[2]], `the view ${m[2]} is declared`)
})

const emptyEmulators = {
  getDockerStatus: { enabled: false, runtime: 'docker', available: false, host: '', local: { available: false }, containers: 0 },
  getDockerDiagnostics: { host: { os: 'linux', arch: 'amd64', cpus: 4, memoryMB: 8192 }, checks: [] },
  getDockerSettings: { settings: {}, schema: [], backends: [] },
  listDockerEmulators: [], getDockerOwn: { own: [], max: 32 }, listDockerSessions: [], listGameUsers: [],
}
const routes = () => ({ ...gamingRoutes(), ...emptyEmulators, getConsolePhotos: { enabled: false, cutout: true, notice: 'A test notice.', wikidata: true } })

const open = (section, admin = true) => () => ({ view: 'store', params: section === undefined ? {} : { section }, routes: routes(), admin })
const selected = (page) => page.until('a chosen tab', () => page.eval("document.querySelector('[role=tablist] [aria-selected=true]')?.textContent || ''"))

for (const [section, tab, words] of [
  ['gaming', 'Consoles & cores', 'Your consoles'],
  ['games-support', 'What this server plays', 'Each console, whether its games play on this server'],
  ['emulators', 'Standalone emulators', 'Where emulators run'],
  ['console-photos', 'Console photos', 'A test notice.'],
  ['performance', 'Consoles & cores', 'How strong this server is'],
  ['region-order', 'Consoles & cores', 'Which version comes first'],
  [undefined, 'Consoles & cores', 'Your consoles'],
  ['no-such-section', 'Consoles & cores', 'Your consoles'],
]) {
  scenario(`an administrator opening the section ${section} gets it, under the tab ${tab}`, open(section), async (page) => {
    await page.see(words)
    assert.equal(await selected(page), tab)
    await page.see('Cores & emulators')
  })
}

scenario('the tabs move between the sections', open('gaming'), async (page) => {
  for (const [tab, words] of [['Standalone emulators', 'Where emulators run'], ['Console photos', 'A test notice.'], ['What this server plays', 'Each console, whether'], ['Consoles & cores', 'Your consoles']]) {
    await page.click('tab', tab)
    await page.see(words)
    assert.equal(await selected(page), tab)
  }
})

for (const section of ['gaming', 'emulators', 'console-photos', 'performance', 'region-order']) {
  scenario(`someone who is not an administrator asking for ${section} gets what this server plays`, open(section, false), async (page) => {
    await page.see('Each console, whether its games play on this server')
    assert.equal(await selected(page), 'What this server plays')
    assert.equal(await page.eval("document.querySelectorAll('[role=tab]').length"), 1)
    await page.settled()
    assert.deepEqual([...new Set(page.calls.map((c) => c.op))].sort(), ['listGameConsoles', 'listGameLibraries'])
  })
}

scenario('a console’s library settings hand back to the host’s Settings', () => ({ ...everyView('games'), params: { path: '/wittyplay/consoles/nes?console=nes&part=library' } }), async (page) => {
  await page.click('link', 'Settings, Libraries')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'settings' })
})
