// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The core picker (PLAY-646), from Consoles & cores and from a game's page: what each core says, choosing, installing and
// using one, and where a console's cores run (PLAY-627). The answers have the shapes of api/cores.rs.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { LIBRARIES } from './fixtures/common.mjs'
import { everyView } from './fixtures/views.mjs'
import { gamingConsoles, gamingRoutes, installed, support } from './fixtures/store.mjs'

const choice = (id, name, more = {}) => ({ id, name, license: 'MIT', installed: true, source: 'installed', support: support('cpu'), ...more })
const CHOICES = [
  choice('testcore-a', 'Test core A1', { license: 'GPL-2.0', recommended: true, strength: 'accuracy', about: 'The careful one.', starts: 2, seconds: 3600, failures: 1, best: true, bios: { files: ['testbios/a.bin'], found: false } }),
  choice('testcore-a2', 'Test core A2', { installed: false, canInstall: true, source: undefined }),
  choice('testcore-custom', 'Test custom core', { source: 'custom', nonCommercial: true }),
  choice('testcore-no', 'Test core nowhere', { installed: false, canInstall: false, support: support('cpu', false) }),
]
/** A console's or a game's core, keeping what is chosen and installed as the module does. */
function core(more = {}) {
  let chosen = '', got = false
  const get = () => ({
    console: 'nes', choice: chosen, effective: chosen || 'testcore-a', canDownload: true,
    choices: CHOICES.map((c) => (c.id === 'testcore-a2' && got ? { ...c, installed: true, source: 'installed' } : c)), ...more,
  })
  return { get, put: ({ body }) => { chosen = body.core; return { core: body.core } }, install: () => { got = true; return installed({ id: 'testcore-a2', name: 'Test core A2', license: 'MIT' }) } }
}
const open = (c, routes = {}) => () => ({ view: 'store', params: { section: 'gaming' }, routes: { ...gamingRoutes(), getConsoleCore: c.get, putConsoleCore: c.put, installCore: c.install, getCoreInstall: { installing: false, received: 0, total: 0 }, ...routes } })
const openPicker = async (page) => { await page.click('button', 'Change core', { nth: 0 }); await page.see('Core for A games') }
const row = (page, name) => page.until(`the row of ${name}`, () => page.eval(`[...document.querySelectorAll('.cp-item')].find((i) => i.querySelector('b').textContent === ${JSON.stringify(name)})?.innerText || ''`))
const count = (page, op) => page.calls.filter((c) => c.op === op).length

const console_ = core()
scenario('each core says what it is good at, what it plays, where it runs and whether it can be had', open(console_), async (page) => {
  await openPicker(page)
  assert.match(await row(page, 'Test core A1'), /Accuracy[\s\S]*Plays now[\s\S]*Recommended[\s\S]*The careful one\.[\s\S]*Here: drawn by the processor[\s\S]*Runs on Linux and Windows\.[\s\S]*testbios\/a\.bin\. Not found yet\.[\s\S]*Started 2 times, 1\.0 h played, 1 failed\. Has gone best on this game\.[\s\S]*Installed · License: GPL-2\.0/)
  assert.match(await row(page, 'Test core A2'), /Not installed · License: MIT/)
  assert.match(await row(page, 'Test custom core'), /Custom[\s\S]*\(non-commercial\)/)
  assert.match(await row(page, 'Test core nowhere'), /Not on this server/)
  assert.equal((await page.find('radio', /^Test core nowhere/)).disabled, true)
  assert.equal((await page.find('radio', /^Automatic/)).checked, true)
})

scenario('install and use downloads with its progress, then plays with it', () => {
  const c = core()
  let asked = 0
  let finish
  const done = new Promise((resolve) => { finish = resolve })
  return open(c, {
    installCore: async () => { await done; return c.install() },
    getCoreInstall: () => { if (++asked > 3) finish(); return { installing: true, received: 1_500_000, total: 3_000_000 } },
  })()
}, async (page) => {
  await openPicker(page)
  await page.click('radio', /^Test core A2/)
  await page.see('It downloads from buildbot.libretro.com')
  await page.click('button', 'Cancel', { within: ['group', 'Install Test core A2'] })
  await page.none('group', 'Install Test core A2')
  assert.equal(count(page, 'installCore'), 0)
  await page.click('radio', /^Test core A2/)
  await page.click('button', 'Install and use')
  assert.deepEqual((await page.called('installCore')).path, { id: 'testcore-a2' })
  await page.see('Downloading Test core A2: 1.5 MB of 3.0 MB')
  assert.deepEqual((await page.called('putConsoleCore')).body, { core: 'testcore-a2' })
  await page.until('the choice shown', async () => (await page.find('radio', /^Test core A2/)).checked === true)
  await page.none('group', 'Install Test core A2')
})

scenario('choosing Automatic again, and an installed core, saves at once', () => open(core())(), async (page) => {
  await openPicker(page)
  await page.click('radio', /^Test custom core/)
  assert.deepEqual((await page.called('putConsoleCore')).body, { core: 'testcore-custom' })
  await page.until('it chosen', async () => (await page.find('radio', /^Test custom core/)).checked === true)
  await page.click('radio', /^Automatic/)
  assert.deepEqual((await page.called('putConsoleCore', { nth: 1 })).body, { core: '' })
  await page.until('the word', () => page.asked.some((a) => a.params?.text === 'The first core installed plays these games'))
})

scenario('a core that cannot be installed says why, naming one that can, and nothing is chosen', () => open(core(), {
  installCore: () => problem(409, 'PLAY409', 'Test core A2 isn’t published for Linux (x86-64), so it can’t be installed on this server. Test core A1 plays Test console A games here instead.'),
})(), async (page) => {
  await openPicker(page)
  await page.click('radio', /^Test core A2/)
  await page.click('button', 'Install and use')
  await page.until('the reason', () => page.asked.some((a) => a.params?.text?.includes('Test core A1 plays Test console A games here instead.')))
  await page.settled()
  assert.equal(count(page, 'putConsoleCore'), 0)
  assert.equal((await page.find('button', 'Install and use')).disabled ?? false, false, 'it can be tried again')
})

scenario('someone who is refused is told so', () => open(core(), { getConsoleCore: () => problem(403, 'PLAY403', 'only an administrator can do that') })(), async (page) => {
  await page.click('button', 'Change core', { nth: 0 })
  await page.see('only an administrator can do that')
})

// From a game's page: the choice is that game's.
const game = (c, admin = true) => () => {
  const base = everyView('games')
  return { ...base, admin, params: { game: '301' }, routes: {
    ...base.routes, listGameLibraries: LIBRARIES, listGameConsoles: gamingConsoles(), listGameEmulators: { emulators: [] },
    checkGame: { ready: true, core: { id: 'testcore-a', name: 'Test core A1', license: 'GPL-2.0' }, bios: [] },
    listGameSaves: [], getGameMetadata: { art: [], scores: [], ages: [], credits: [] }, getGameMeta: { note: '', favourite: false }, getItemAchievements: {},
    listGameVersions: { versions: [] }, getGameCore: c.get, putGameCore: c.put, installCore: c.install, getCoreInstall: { installing: false, received: 0, total: 0 } } }
}

scenario('a game’s own core is chosen from its page, and can go back to the console’s', game(core({ consoleDefault: 'testcore-a' })), async (page) => {
  await page.click('button', 'Change core')
  await page.see('Test core A1, chosen for every A game in Settings, Consoles & cores.')
  await page.click('radio', /^Test custom core/)
  const c = await page.called('putGameCore')
  assert.deepEqual([c.path, c.body], [{ id: '301' }, { core: 'testcore-custom' }])
  await page.until('the word', () => page.asked.some((a) => a.params?.text === 'Test custom core plays this game from the next start'))
  await page.click('radio', /^Same as other A games/)
  assert.deepEqual((await page.called('putGameCore', { nth: 1 })).body, { core: '' })
})

scenario('someone who is not an administrator is offered no core to change', game(core(), false), async (page) => {
  await page.see('The core that plays this game.')
  await page.settled()
  await page.none('button', 'Change core')
})

const collection = () => {
  const base = everyView('games')
  const consoles = gamingConsoles()
  return { ...base, params: { library: '7', console: 'nes' }, routes: { ...base.routes, listGameConsoles: consoles.map((c) => (c.id === 'nes' ? { ...c, count: 4, coreSupport: { 'testcore-a': support('gpu'), 'testcore-a2': support('cpu', false) } } : c)) } }
}

scenario('a console’s own page says where each of its cores runs and which is installed', collection, async (page) => {
  const words = await page.until('the cores', () => page.eval("document.querySelector('section.gm-cores')?.innerText || ''"))
  assert.match(words, /Where A games run/)
  assert.match(words, /Test core A1\s+On this server: drawn on a graphics card\. Runs on [^\n]*Windows[^\n]*\s+Installed/)
  assert.match(words, /Test core A2\s+On this server: not published for this server\./)
})
