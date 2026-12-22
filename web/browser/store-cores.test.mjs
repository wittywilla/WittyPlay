// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Consoles & cores (PLAY-627): each console's standing, installing, removing and choosing cores, BIOS files.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { CORE_A1, CORE_A2, gamingConsoles, gamingRoutes, gamingView, installed, support } from './fixtures/store.mjs'

const open = (routes = {}, more = {}) => () => ({ view: 'store', params: { section: 'gaming' }, routes: { ...gamingRoutes(), ...routes }, ...more })
const count = (page, op) => page.calls.filter((c) => c.op === op).length

/** The card of a console, as words. */
const card = (page, name) => page.until(`the card of ${name}`, () => page.eval(`[...document.querySelectorAll('article.gm-setup')].find((a) => a.querySelector('h3')?.textContent === ${JSON.stringify(name)})?.innerText || ''`))
const openDetails = (page, name) => page.eval(`[...document.querySelectorAll('article.gm-setup')].find((a) => a.querySelector('h3').textContent === ${JSON.stringify(name)}).querySelector('details').open = true`)

scenario('each console says where it stands, and the ones with games come first', open(), async (page) => {
  await page.see('1 of 4 consoles with games is ready to play.')
  assert.match(await card(page, 'Test console A'), /12 games[\s\S]*Ready to play[\s\S]*processor draws these games[\s\S]*Plays with, automatically[\s\S]*Test core A1[\s\S]*The careful one\./)
  assert.match(await card(page, 'Test console B'), /3 games[\s\S]*Needs a core[\s\S]*Install Test core B/)
  assert.match(await card(page, 'Test console C'), /1 game\b[\s\S]*Needs a BIOS file[\s\S]*testbios\/c\.bin[\s\S]*BIOS[\s\S]*Play/)
  assert.match(await card(page, 'Test console D'), /Not playable yet[\s\S]*Test console D cannot be played yet\./)
  await page.see('Every other console (1)')
  assert.deepEqual(await page.eval("[...document.querySelectorAll('.gm-setups > article h3')].map((h) => h.textContent).slice(0, 4)"), ['Test console A', 'Test console B', 'Test console D', 'Test console C'], 'most games first')
  assert.equal(count(page, 'installCore'), 0, 'nothing is installed by looking')
})

scenario('the BIOS files of a console say which are found and where each came from', open(), async (page) => {
  await card(page, 'Test console C')
  await openDetails(page, 'Test console C')
  const words = await card(page, 'Test console C')
  assert.match(words, /BIOS files this console needs, which you supply:/)
  assert.match(words, /testbios\/c\.bin\s*Not found yet\. The console cannot start without it/)
  assert.match(words, /testbios\/c2\.bin\s*Found\. A second region/)
  assert.match(words, /In this server’s BIOS folder:\s*c2\.bin\s*In use\. Europe\. Found by its checksum in Test console C\/BIOS\./)
  assert.match(words, /found in a system folder/)
  await page.see('Make a folder named BIOS inside a console’s games folder')
  await page.see('You can also put files straight into /data/bios.')
})

scenario('installing a core shows its licence first, and Cancel installs nothing', open({ installCore: installed({ id: 'testcore-b', name: 'Test core B', license: 'MPL-2.0' }) }), async (page) => {
  await page.click('button', 'Install Test core B', { nth: 0 })
  await page.see('Install Test core B?')
  await page.see('Test core B: MPL-2.0')
  await page.see('buildbot.libretro.com')
  await page.click('button', 'Cancel', { within: ['dialog', /Install/] })
  await page.none('dialog', /Install/)
  await page.settled()
  assert.equal(count(page, 'installCore'), 0)
  await page.click('button', 'Install Test core B', { nth: 0 })
  await page.click('button', 'Install', { within: ['dialog', /Install/] })
  const c = await page.called('installCore')
  assert.deepEqual([c.path, c.body], [{ id: 'testcore-b' }, {}])
  assert.deepEqual(await page.askedFor('notify'), { text: 'Test core B installed', tone: 'info' })
  await page.called('getGaming', { nth: 1 })
  await page.called('listGameConsoles', { nth: 0 })
})

scenario('installing all the recommended cores installs each in turn', open({
  getGaming: gamingView({ consoles: gamingConsoles().map((c) => (c.id === 'gba' ? { ...c, totalGames: 4 } : c)) }),
  installCore: ({ path }) => installed({ id: path.id, name: path.id, license: 'MIT' }),
}), async (page) => {
  await page.click('button', 'Install all 2 recommended cores')
  await page.see('Install 2 cores?')
  await page.see('Test core B: MPL-2.0')
  await page.see('Test core E: GPL-2.0')
  await page.click('button', 'Install', { within: ['dialog', /Install/] })
  await page.called('installCore', { nth: 1 })
  assert.deepEqual(page.calls.filter((c) => c.op === 'installCore').map((c) => c.path.id), ['testcore-e', 'testcore-b'])
})

// The handler's own words for a core with no build here (platforms.rs no_build_refusal) and for one the download server
// does not have (cores.rs do_install).
for (const [status, words] of [
  [409, 'Test core A2 isn’t published for Linux (x86-64), so it can’t be installed on this server.'],
  [502, "Test core A2 isn't on the download server for Linux (x86-64) right now."],
]) {
  scenario(`a first core that is not there (${status}) offers the console's next one, with its licence`, open({
    getGaming: gamingView({ consoles: gamingConsoles().map((c) => (c.id === 'nes' ? { ...c, ready: false, reason: 'core', installed: [], cores: [CORE_A2, CORE_A1], coreSupport: { 'testcore-a': support(), 'testcore-a2': support() } } : c)), cores: [] }),
    installCore: () => problem(status, `PLAY${status}`, words),
  }), async (page) => {
    await page.click('button', 'Install Test core A2', { nth: 0 })
    await page.click('button', 'Install', { within: ['dialog', /Install/] })
    await page.see('Install Test core A1?')
    await page.see('Test core A1: GPL-2.0')
    assert.equal((await page.askedFor('notify')).text, 'Test core A2 isn’t built for this server. Test core A1 is the next choice.')
    await page.click('button', 'Cancel', { within: ['dialog', /Install/] })
  })
}

scenario('a core that fails to install for another reason says why and offers no other', open({
  installCore: () => problem(502, 'PLAY502', 'The core could not be installed: the connection ended'),
}), async (page) => {
  await page.click('button', 'Install Test core B', { nth: 0 })
  await page.click('button', 'Install', { within: ['dialog', /Install/] })
  assert.equal((await page.askedFor('notify')).text, 'The core could not be installed: the connection ended')
  await page.settled()
  await page.none('dialog', /Install/)
})

scenario('a core this server installed can be removed, and one it did not cannot', open({ removeCore: { ok: true } }), async (page) => {
  await card(page, 'Test console A')
  await openDetails(page, 'Test console A')
  await openDetails(page, 'Test console C')
  assert.match(await card(page, 'Test console A'), /Test core A1[\s\S]*Recommended[\s\S]*License: GPL-2\.0[\s\S]*Remove/)
  assert.match(await card(page, 'Test console C'), /Ready\b/)
  await page.none('button', 'Remove Test core C')
  await page.click('button', 'Remove Test core A1')
  const c = await page.called('removeCore')
  assert.deepEqual(c.path, { id: 'testcore-a' })
  assert.equal((await page.askedFor('notify')).text, 'Test core A1 removed')
  await page.called('getGaming', { nth: 1 })
})

scenario('without prebuilt cores the page says to install them by hand', open({ getGaming: gamingView({ canDownload: false }) }), async (page) => {
  await page.see('There are no prebuilt cores for this platform.')
  await page.settled()
  await page.none('button', /^Install/)
})

scenario('the core of a console is chosen in the picker, and saved as the console’s default', open({
  getConsoleCore: ({ n }) => ({
    console: 'nes', choice: n > 1 ? 'testcore-a2' : '', effective: n > 1 ? 'testcore-a2' : 'testcore-a', canDownload: true,
    choices: [
      { id: 'testcore-a', name: 'Test core A1', license: 'GPL-2.0', installed: true, source: 'installed', recommended: true, support: support('gpu') },
      { id: 'testcore-a2', name: 'Test core A2', license: 'MIT', installed: true, source: 'installed', support: support('cpu') },
    ],
  }),
  putConsoleCore: { ok: true },
}), async (page) => {
  await page.click('button', 'Change core', { nth: 0 })
  await page.see('Core for A games')
  await page.click('radio', /^Test core A2/)
  const c = await page.called('putConsoleCore')
  assert.deepEqual([c.path, c.body], [{ console: 'nes' }, { core: 'testcore-a2' }])
  assert.equal((await page.askedFor('notify')).text, 'Test core A2 plays A games from the next start')
})

scenario('a person who is not an administrator gets only what this server plays', open({}, { admin: false }), async (page) => {
  await page.see('What this server plays')
  await page.settled()
  await page.none('tab', 'Consoles & cores')
  await page.none('tab', 'Standalone emulators')
  await page.none('tab', 'Console photos')
  await page.none('button', /^Install/)
  assert.equal(count(page, 'getGaming'), 0)
  assert.equal(count(page, 'getGamingSettings'), 0)
  assert.equal(count(page, 'getCustomCores'), 0)
})
