// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What this server plays (PLAY-629): Plays here, Plays once set up and Not on this server, and how each plays.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { LIBRARIES } from './fixtures/common.mjs'
import { gamingConsoles, gamingRoutes, installed } from './fixtures/store.mjs'

const list = () => {
  const [a, b, , d] = gamingConsoles()
  return [
    { ...a, ready: true, software: true, softwareWhy: 'no-card', notice: 'They can run slower here.', count: 12, standaloneEmulators: [{ id: 'testemu', name: 'Test emulator', version: '2.0', ready: true }] },
    { ...a, id: 'ps1', name: 'Test console F', installed: [installed({ id: 'testcore-f', name: 'Test core F', license: 'MIT' })], playsOn: 'testcore-f', ready: true, totalGames: 1, standaloneEmulators: [], software: false, notice: '', coreSupport: { 'testcore-f': { here: { os: 'linux', build: true, draws: 'gpu' }, platforms: [] } } },
    { ...a, id: 'ps2', name: 'Test console G', installed: [], standalone: 'testemu', standaloneEmulators: [{ id: 'testemu', name: 'Test emulator', version: '2.0', ready: true }], software: false, notice: '', totalGames: 0 },
    { ...b, biosMissing: 'testbios/b.bin', message: 'Needs a core installed.' },
    { ...d, reason: 'unavailable', message: 'Test console D cannot be played yet.' },
    { ...d, id: 'wii', name: 'Test console H', reason: 'gpu', message: 'Needs a graphics card this server does not have.' },
  ]
}
const open = (routes = {}, more = {}) => () => ({ view: 'store', params: { section: 'games-support' }, routes: { ...gamingRoutes(), listGameConsoles: list(), ...routes }, ...more })
/** The words under one of the three headings. */
const group = (page, title) => page.until(`the ${title} group`, () => page.eval(`document.querySelector('section.set-card[aria-label="${title}"]')?.innerText || ''`))

scenario('each console is under the heading that is true for it, saying how it plays or what it lacks', open(), async (page) => {
  const here = await group(page, 'Plays here')
  assert.match(here, /Test console A · 12 games\s+On Test core A1, drawn by the processor, as there’s no graphics card games can use\. Also in Test emulator\. They can run slower here\./)
  assert.match(here, /Test console F · 1 game\b\s+On Test core F, on a graphics card\./)
  assert.match(here, /Test console G\s+In Test emulator 2\.0, on this server\./)
  const setup = await group(page, 'Plays once set up')
  assert.match(setup, /Test console B · 3 games\s+Needs a core installed\.\s+Needs a BIOS of your own: testbios\/b\.bin\./)
  const not = await group(page, 'Not on this server')
  assert.match(not, /Test console D[^\n]*\s+Test console D cannot be played yet\./)
  assert.match(not, /Test console H[^\n]*\s+Needs a graphics card this server does not have\./)
  assert.doesNotMatch(here, /Test console B|Test console D/)
})

scenario('Check again asks the server afresh', open({ listGameConsoles: ({ n }) => (n === 1 ? list() : list().map((c) => ({ ...c, name: `${c.name} again` }))) }), async (page) => {
  await page.see('Test console A')
  await page.click('button', /Check again/)
  await page.called('listGameConsoles', { nth: 1 })
  await page.see('Test console A again')
})

scenario('an administrator is shown where to set consoles and emulators up, and goes there', open(), async (page) => {
  await page.see('Set up consoles in Consoles & cores')
  await page.click('link', 'Consoles & cores')
  await page.called('getGaming')
  await page.see('Your consoles')
})

scenario('someone who is not an administrator sees what plays and no way to set up', open({ listGameLibraries: LIBRARIES }, { admin: false }), async (page) => {
  await group(page, 'Plays here')
  await page.gone('Set up consoles in')
  await page.settled()
  assert.deepEqual([...new Set(page.calls.map((c) => c.op))].sort(), ['listGameConsoles', 'listGameLibraries'])
})

scenario('a list that cannot be read offers to try again', open({ listGameConsoles: ({ n }) => (n === 1 ? problem(503, 'PLAY503', 'WittyPlay can’t reach its data right now') : list()) }), async (page) => {
  await page.click('button', /Try again|Retry/)
  await group(page, 'Plays here')
})
