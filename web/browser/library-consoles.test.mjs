// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// WittyPlay's Consoles page (/wittyplay/consoles) and one console's page with its tabs (/wittyplay/consoles/:id), used as a person would.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { CONSOLES, closeTip, routes } from './fixtures/library.mjs'

const at = (path, more = {}, extra = {}) => () => ({ view: 'games', params: { path }, routes: routes(more), ...extra })
const consoles = at('/wittyplay/consoles')
const grid = (page) => page.eval("[...document.querySelectorAll('.wplay-console')].map((b) => [b.querySelector('b').textContent, b.querySelector('.wplay-console-count').textContent, b.querySelector('.wplay-console-dot').classList[1]])")
const panel = (page) => page.eval("document.querySelector('.wplay-console-panel')?.innerText ?? ''")
const panelWhen = (page, what) => page.until(`the panel to say ${what}`, async () => (await panel(page)).includes(what))

// What one console's page asks for, tab by tab.

const core = { id: 'corec', name: 'Test core C', license: 'GPL' }
const gaming = {
  runner: 'ok', encoders: [], canDownload: true, coresDir: '/cores', systemDir: '/system', running: 0, biosFolder: 'BIOS', cores: [],
  consoles: CONSOLES.map((c) => (c.id === 'snes' ? { ...c, cores: [core], installed: [] } : c)),
}
const control = { console: 'nes', pad: { face: [], meta: [], buttons: [] }, controls: [], targets: [], defaults: { gamepad: {}, keyboard: {}, remote: {}, touch: { portrait: { items: [] }, landscape: { items: [] } }, options: {} }, saved: { keyboard: null, touch: {} }, game: 0, profiles: [], background: {} }
const settingsView = (values) => ({ resolved: { values, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 0 })
const parts = {
  getGaming: gaming,
  getGamingSettings: {},
  listCoreFixes: { fixes: [] },
  installCore: {},
  getGameSettingsSchema: { settings: [{ key: 'display.test', group: 'display', label: 'Test setting', kind: 'toggle', default: false }], presets: [], levels: [], maxSlot: 9, undoSlot: 10, prevAutoSlot: 11 },
  getGameSettings: settingsView({ 'display.test': false }),
  putGameSettings: settingsView({ 'display.test': true }),
  getConsoleControls: ({ path }) => ({ ...control, console: path.console }),
  listGameProfiles: [],
}
scenario('the consoles page lists those with games, most first, and whether each plays here', consoles, async (page) => {
  await closeTip(page)
  await page.find('heading', 'Consoles with games')
  assert.deepEqual(await grid(page), [['A', '2 games', 'ready'], ['B', '2 games', 'ready'], ['C', '1 game', 'setup'], ['D', '1 game', 'not-here']])
  await page.called('listGameConsoles')
  // The first is chosen and shown beside the grid.
  await panelWhen(page, 'Test console A')
  const a = await panel(page)
  for (const w of ['8-bit', '1983 to 1995', 'Cartridges', '1 to 2 players', 'In your library', '2 games', 'Test core A', 'Plays here', 'Browse games', 'Settings']) assert.ok(a.includes(w), `${w} in ${a}`)
})

scenario('each console says whether it plays here: ready, drawn by the processor, to set up, or not on this server', consoles, async (page) => {
  await closeTip(page)
  await page.click('button', /^B/)
  await panelWhen(page, 'Drawn by this server’s processor: no graphics card games can use.')
  assert.ok((await panel(page)).includes('Plays here'))
  await page.click('button', /^C/)
  await panelWhen(page, 'Once set up')
  await panelWhen(page, 'Needs a core installed.')
  await page.click('button', /^D/)
  await panelWhen(page, 'Not on this server')
  await panelWhen(page, 'This server has no graphics card for these games.')
  assert.equal((await page.find('button', /^D/)).pressed, true)
  assert.equal((await page.find('button', /^A/)).pressed, false)
})

scenario('Browse games opens that console’s games, and a second click on a chosen console does too', consoles, async (page) => {
  await closeTip(page)
  await page.click('button', /^B/)
  await panelWhen(page, 'Test console B')
  await page.click('link', /Browse games$/)
  await page.find('heading', 'Test console B')
  await page.called('listGames', { where: (c) => c.query.console === 'gb' && c.query.sort === 'title' && c.query.library === '7' })
  await page.click('button', 'Back to every console')
  await page.click('link', 'Consoles', { within: ['navigation', 'Views'] })
  await page.click('button', /^C/)
  await panelWhen(page, 'Test console C')
  await page.click('button', /^C/)
  await page.called('listGames', { where: (c) => c.query.console === 'snes' && c.query.sort === 'title' })
})

scenario('Settings opens the console’s own page, and its back link returns', () => at('/wittyplay/consoles', parts)(), async (page) => {
  await closeTip(page)
  await page.click('button', /^B/)
  await panelWhen(page, 'Test console B')
  await page.click('link', /Settings$/, { within: ['region', 'Test console B'] })
  await page.find('heading', 'B settings')
  await page.click('link', /Consoles$/)
  await page.find('heading', 'Consoles with games')
})

scenario('the page’s tabs lead to the other pages', consoles, async (page) => {
  await closeTip(page)
  assert.equal(await page.eval("document.querySelector('nav[aria-label=Views] [aria-current=page]').textContent"), 'Consoles')
  await page.click('link', 'All games', { within: ['navigation', 'Views'] })
  await page.find('heading', 'Test games')
  await page.click('link', 'Consoles', { within: ['navigation', 'Views'] })
  await page.find('heading', 'Consoles with games')
  await page.click('link', 'Memories', { within: ['navigation', 'Views'] })
  assert.match(JSON.stringify(await page.askedFor('navigate')), /tab=memories/)
})

const empty = CONSOLES.map((c) => ({ ...c, count: 0, totalGames: 0 }))
scenario('with no games anywhere, the consoles that play here are shown, and no others', at('/wittyplay/consoles', { listGameConsoles: empty }), async (page) => {
  await closeTip(page)
  await page.find('heading', 'Consoles that play here')
  assert.deepEqual((await grid(page)).map((c) => c[0]), ['A', 'B', 'E'])
  await panelWhen(page, '0 games')
  await page.none('link', /Browse games$/)
})

scenario('with no games and nothing that plays, the page says how games arrive', at('/wittyplay/consoles', { listGameConsoles: empty.map((c) => ({ ...c, ready: false, reason: 'core' })) }), async (page) => {
  await closeTip(page)
  await page.see('No console has games here yet. An administrator adds a games library in Settings.')
})

scenario('consoles that can’t be read are said so', at('/wittyplay/consoles', { listGameConsoles: problem(500, 'WP500', 'no') }), async (page) => {
  await closeTip(page)
  await page.see('The consoles couldn’t be read. Try again in a moment.')
  // The panel beside the games asks for consoles too; the refused answer is the only error.
  page.session.errors.length = 0
})

scenario('a library being scanned shows the consoles its games are sorted into so far', at('/wittyplay/consoles', {
  listGameConsoles: empty,
  getGamesScanning: { scanning: [{ library: 7, name: 'Test games', found: 1204, consoles: { nes: 1200, md: 4 }, files: 4851, total: 12709 }] },
}), async (page) => {
  await closeTip(page)
  await page.see('Finding your games: 1,204 found so far in Test games')
  await page.until('the consoles found', async () => JSON.stringify((await grid(page)).map((c) => c.slice(0, 2))) === JSON.stringify([['A', '1,200 found so far'], ['E', '4 found so far']]))
  await page.none('link', /Browse games$/)
})

const photo = (variant, keepNames = false) => ({
  imageUrl: 'data:image/gif;base64,R0lGODlhAQABAIAAAP///wAAACwAAAAAAQABAAACAkQBADs=', credit: 'A Test Person', license: 'CC0', licenseUrl: 'https://example.test/licence', pageUrl: 'https://example.test/photo', source: 'Wikimedia Commons', changed: 'background removed',
  variant, variants: [{ id: 'one', label: 'First shape', short: 'A' }, { id: 'two', label: 'Second shape', short: 'Other A' }], keepNames,
})
scenario('a console’s photo is credited, and an administrator chooses which version of the console it shows', at('/wittyplay/consoles', {
  getConsolePhoto: ({ path }) => path.id === 'nes' ? photo('one') : problem(404, 'WM404', 'no picture of this console'),
  putConsolePhotoVariant: ({ body }) => photo(body.variant ?? 'two', body.keepNames ?? false),
}), async (page) => {
  await closeTip(page)
  await panelWhen(page, 'Photo: A Test Person, CC0, Wikimedia Commons, background removed')
  await page.until('the picture drawn', () => page.eval("!!document.querySelector('.wplay-console-panel img.wplay-console-photo')"))
  await page.click('button', 'Second shape', { within: ['group', 'Photo of'] })
  const call = await page.called('putConsolePhotoVariant')
  assert.deepEqual([call.path.id, call.body], ['nes', { variant: 'two' }])
  await page.until('the second chosen', async () => (await page.find('button', 'Second shape', { within: ['group', 'Photo of'] })).pressed === true)
  // Its name everywhere follows the photo unless unticked.
  await page.click('checkbox', /^Call it Other A everywhere/)
  assert.deepEqual((await page.called('putConsolePhotoVariant', { nth: 1 })).body, { keepNames: true })
  await page.until('unticked', async () => (await page.find('checkbox', /^Call it Other A everywhere/)).checked === false)
})

scenario('on a phone, choosing a console opens its details as a sheet, which closes', consoles, async (page) => {
  await page.b.send('Emulation.setDeviceMetricsOverride', { width: 390, height: 800, deviceScaleFactor: 1, mobile: false }, page.top)
  await closeTip(page)
  await page.until('no panel', () => page.eval("!!document.querySelector('.wplay-consoles.phone') && !document.querySelector('.wplay-console-panel')"))
  await page.click('button', /^C/)
  await page.find('dialog', 'Test console C')
  await page.see('Needs a core installed.')
  // The sheet slides up: Close is pressed once it has stopped, not where it was on the way.
  await page.until('the sheet to stop', () => page.eval("document.getAnimations().every((a) => a.playState !== 'running' || a.effect.getTiming().iterations === Infinity)"))
  await page.click('button', 'Close')
  await page.none('dialog')
  await page.click('button', /^D/)
  await page.find('dialog', 'Test console D')
  await page.press('Escape')
  await page.none('dialog')
})

// ---- one console's page

const tabs = async (page, name) => {
  await page.find('tab', /./, { within: ['tablist', `${name} settings`] })
  return (await page.all('tab', undefined, { within: ['tablist', `${name} settings`] })).map((t) => [t.name, t.selected === true])
}
const consolePage = (id, part, more = {}, extra = {}) => at(`/wittyplay/consoles/${id}?console=${id}${part ? `&part=${part}` : ''}`, { ...parts, ...more }, extra)

scenario('a console’s page has its tabs, and an administrator starts on Core and BIOS', consolePage('snes'), async (page) => {
  await closeTip(page)
  await page.find('heading', 'C settings')
  assert.deepEqual(await tabs(page, 'C'), [['Core and BIOS', true], ['Game settings', false], ['Controls', false], ['Library', false]])
  // Only this console's card, not the whole of the server's cores page.
  await page.find('heading', 'Test console C')
  await page.see('Needs a core')
  await page.gone('Test console A')
  await page.click('button', 'Install Test core C')
  await page.find('dialog', 'Install Test core C?')
  await page.click('button', 'Install', { within: ['dialog', 'Install Test core C?'] })
  assert.deepEqual((await page.called('installCore')).path, { id: 'corec' })
  await page.called('getGaming', { nth: 1 })
})

scenario('the Core tab of a console the server does not know says so', consolePage('other', 'core'), async (page) => {
  await closeTip(page)
  await page.see('This server doesn’t know this console.')
})

scenario('Game settings shows that console’s settings and saves a change for it', consolePage('nes', 'core'), async (page) => {
  await closeTip(page)
  await page.click('tab', 'Game settings')
  await page.find('checkbox', 'Test setting')
  assert.deepEqual((await page.called('getGameSettings')).query, { console: 'nes' })
  assert.deepEqual(await tabs(page, 'A'), [['Core and BIOS', false], ['Game settings', true], ['Controls', false], ['Library', false]])
  await page.click('checkbox', 'Test setting')
  assert.deepEqual((await page.called('putGameSettings')).body, { level: 'console', console: 'nes', settings: { 'display.test': true }, coreOptions: {} })
  await page.until('the box ticked', async () => (await page.find('checkbox', 'Test setting')).checked === true)
})

scenario('Controls shows that console’s controls', consolePage('nes', 'core'), async (page) => {
  await closeTip(page)
  await page.click('tab', 'Controls')
  const call = await page.called('getConsoleControls')
  assert.equal(call.path.console, 'nes')
  assert.ok(call.query.device, 'the controls are asked for this device')
  await page.called('listGameControllers')
  await page.find('heading', 'Controllers')
  await page.until('the tab chosen', async () => (await tabs(page, 'A')).find((t) => t[0] === 'Controls')[1])
})

scenario('Library says where a console’s games come from, and links to the libraries setting', consolePage('nes', 'core'), async (page) => {
  await closeTip(page)
  await page.click('tab', 'Library')
  await page.see('Which folders A games come from, a library’s console and how files are named are in Settings, Libraries.')
  await page.click('link', 'Settings, Libraries')
  assert.match(JSON.stringify(await page.askedFor('navigate')), /settings/)
})

scenario('someone who is not an administrator has only Game settings and Controls', consolePage('nes', 'core', {}, { admin: false }), async (page) => {
  await closeTip(page)
  await page.find('checkbox', 'Test setting')
  assert.deepEqual(await tabs(page, 'A'), [['Game settings', true], ['Controls', false]])
  await page.none('tab', 'Core and BIOS')
  assert.equal(page.calls.some((c) => c.op === 'getGaming'), false)
})
