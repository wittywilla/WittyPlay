// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The game pictures page (PLAY-637): box art fitted or filled or each game in its case, for every game, a console or one game;
// the person's own choices or the server's; export and import of a .wittyplay file; and brand logos.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { deviceChoices, GAME, pictureStore, WARNING } from './fixtures/admin.mjs'
import { everyView } from './fixtures/views.mjs'

function world({ admin = true, choices, more = {}, ...store } = {}) {
  return {
    view: 'games',
    admin,
    params: { path: '/wittyplay/pictures' },
    init: deviceChoices(choices),
    routes: { ...everyView('games').routes, ...pictureStore(store).routes, getGame: GAME, ...more },
  }
}

const EVERYONE = 'This server’s, for everyone'
const radio = (page, group, name, nth) => page.click('radio', name, { within: ['radiogroup', group], nth })
const checked = (page, group) => page.eval(`[...document.querySelectorAll('[role=radiogroup]')].filter((g) => (g.getAttribute('aria-label') || document.getElementById(g.getAttribute('aria-labelledby'))?.textContent) === ${JSON.stringify(group)}).map((g) => { const on = g.querySelector('[aria-checked=true]'); return (on?.querySelector('b') ?? on)?.textContent })[0]`)
const filled = (page) => page.eval("document.querySelectorAll('.gpic-samples .gpic-filled').length")
const saved = async (page, nth) => (await page.called('putGamePictures', { nth })).body
const calls = (page, op) => page.calls.filter((c) => c.op === op)

scenario('every choice is offered, with a preview of each shape of cover', () => world(), async (page) => {
  await page.see('How each game’s picture is shown in WittyPlay')
  for (const t of ['Every game', 'In its case or cartridge', 'Box art filled', 'Box art fitted', 'Cartridges and cards', 'Discs', 'On the label', 'Each console', 'Single games', 'None yet.', 'Brand logos']) await page.see(t)
  assert.deepEqual(await page.eval("[...document.querySelectorAll('.gpic-samples li')].map((li) => li.innerText.trim())"), ['A tall cover', 'A wide cover', 'A square cover'])
  await page.see('Test console A')
  await page.see('Test console B')
})

scenario('a person’s own choice redraws the preview and is not sent to the server', () => world(), async (page) => {
  await radio(page, 'Picture', /^Box art filled/)
  await page.until('three filled covers', async () => (await filled(page)) === 3)
  assert.equal(await checked(page, 'Picture'), 'Box art filled')
  // With box art there is no case or label to choose.
  await page.gone('Cartridges and cards')
  await radio(page, 'Picture', /^Box art fitted/)
  await page.until('no filled cover', async () => (await filled(page)) === 0)
  await page.settled()
  assert.equal(calls(page, 'putGamePictures').length, 0)
})

scenario('the panel picture, the app’s pictures and the game size are a person’s own', () => world(), async (page) => {
  await radio(page, 'The picture beside the games', /^In its case or cartridge/)
  await page.until('it to be chosen', async () => (await checked(page, 'The picture beside the games')) === 'In its case or cartridge')
  await radio(page, 'Games on Home and the rest of the app', /^Just their box art/)
  await page.until('it to be chosen', async () => (await checked(page, 'Games on Home and the rest of the app')) === 'Just their box art')
  await page.click('button', 'Large')
  await page.until('large', () => page.eval("document.querySelector('[aria-label=Large]').getAttribute('aria-pressed') === 'true'"))
  await page.click('radio', EVERYONE)
  await page.gone('The picture beside the games')
  await page.gone('Game size')
})

scenario('an administrator’s choice for everyone is sent whole: picture, a family’s way and the label', () => world(), async (page) => {
  await page.click('radio', EVERYONE)
  await page.see('These are what everyone sees until they choose their own.')
  await radio(page, 'Cartridges and cards', 'At an angle')
  const first = await saved(page, 0)
  assert.equal(first.wittyplay, 1)
  assert.equal(first.default.cases['cart-8bit'], 'cart-nes-angled')
  assert.equal(first.default.cases['cart-pocket'], 'cart-pocket-angled')
  assert.equal(first.default.cases.dvd, undefined)
  await radio(page, 'Discs', 'The disc alone')
  const second = await saved(page, 1)
  assert.equal(second.default.cases.dvd, 'disc-bare')
  assert.equal(second.default.cases['cart-8bit'], 'cart-nes-angled')
  await radio(page, 'On the label', /^Game logo/)
  assert.equal((await saved(page, 2)).default.label, 'logo')
  await radio(page, 'Picture', /^Box art filled/)
  const last = await saved(page, 3)
  assert.equal(last.default.picture, 'filled')
  assert.deepEqual(last.consoles, {})
  assert.ok(!('games' in last))
  await page.until('the preview to follow', async () => (await filled(page)) === 3)
})

scenario('a console has its own choice, and can go back to every game’s', () => world(), async (page) => {
  await page.click('radio', EVERYONE)
  await page.click('button', 'Change Test console A')
  await page.see('Games for Test console A')
  await radio(page, 'Case', /^Cartridge box/)
  assert.deepEqual((await saved(page, 0)).consoles, { nes: { case: 'box-cart' } })
  assert.equal(await page.eval("document.querySelector('.gpic-more').getAttribute('aria-expanded')"), 'false')
  await page.click('button', 'Show every style')
  await page.until('every style', () => page.eval("!!document.querySelector('.gpic-more[aria-expanded=true]')"))
  await radio(page, 'On the label', /^Title/)
  assert.deepEqual((await saved(page, 1)).consoles.nes, { case: 'box-cart', label: 'title' })
  await page.click('button', 'As every game')
  assert.deepEqual((await saved(page, 2)).consoles, {})
  await page.click('button', 'Done')
  await page.gone('Games for Test console A')
})

scenario('a single game listed for the server is changed and removed', () => world({ games: { 301: { picture: 'filled' } } }), async (page) => {
  await page.click('radio', EVERYONE)
  await page.see('Test game 1')
  await page.click('button', 'Change Test game 1')
  await page.see('How Test game 1 is pictured')
  await page.click('radio', 'For everyone here')
  await radio(page, 'Picture', /^Box art fitted/)
  const put = await page.called('putGamePicture')
  assert.deepEqual([put.path, put.body], [{ id: '301' }, { picture: 'fitted' }])
  await page.click('button', 'Back to as before')
  assert.deepEqual((await page.called('putGamePicture', { nth: 1 })).body, {})
  await page.click('button', 'Done')
  await page.see('None yet.')
})

scenario('Remove takes the server’s choice for a game away', () => world({ games: { 301: { picture: 'filled' } } }), async (page) => {
  await page.click('radio', EVERYONE)
  await page.click('button', 'Remove the choice for Test game 1')
  const put = await page.called('putGamePicture')
  assert.deepEqual([put.path, put.body], [{ id: '301' }, {}])
  await page.see('None yet.')
})

scenario('a person’s own game is listed, and Remove forgets it here only', () => world({ choices: { wittyplayPictures: { games: { 301: { picture: 'filled' } } } } }), async (page) => {
  await page.see('Test game 1')
  await page.click('button', 'Remove the choice for Test game 1')
  await page.see('None yet.')
  assert.equal(calls(page, 'putGamePicture').length, 0)
})

scenario('a person’s own choices are exported with each game’s name and console', () => world({ choices: { wittyplayPictures: { default: { picture: 'filled' }, consoles: { gb: { label: 'title' } }, games: { 301: { picture: 'fitted' } } } } }), async (page) => {
  await page.see('Test game 1')
  await page.click('button', 'Export…')
  const file = await page.askedFor('save')
  assert.equal(file.name, 'My game pictures'.toLowerCase().replaceAll(' ', '-') + '.wittyplay')
  assert.equal(file.type, 'application/vnd.wittyplay+json')
  const doc = JSON.parse(file.text ?? file.data)
  assert.deepEqual(doc, { wittyplay: 1, name: 'My game pictures', generator: 'WittyMediaServer', default: { picture: 'filled' }, consoles: { gb: { label: 'title' } }, games: [{ match: { item: 301, file: 'Test game 1.nes', title: 'Test game 1', console: 'nes' }, picture: 'fitted' }] })
  await page.see('Saved your choices as a .wittyplay file.')
})

scenario('the server’s choices are exported from the module’s own file route', () => world({ server: { default: { picture: 'filled' } } }), async (page) => {
  await page.click('radio', EVERYONE)
  await page.click('button', 'Export…')
  await page.called('downloadGamePictures')
  const file = await page.askedFor('save')
  assert.equal(file.name, 'server-game-pictures.wittyplay')
  assert.deepEqual(JSON.parse(file.text ?? file.data), { wittyplay: 1, name: 'This server', default: { picture: 'filled' } })
  await page.see('Saved this server’s choices as a .wittyplay file.')
})

const FILE = JSON.stringify({ wittyplay: 1, default: { picture: 'filled' }, games: [{ match: { title: 'Test game 1' }, picture: 'fitted' }, { match: { title: 'Nowhere' }, picture: 'filled' }] })
const importFile = (page, text, name = 'mine.wittyplay') => page.chooseFile('input[type=file]', name, text, 'application/vnd.wittyplay+json')

scenario('a file is imported for yourself: the server matches its games, and nothing is set for everyone', () => world(), async (page) => {
  await page.see('Every game')
  await importFile(page, FILE)
  assert.deepEqual((await page.called('checkGamePictures')).body, JSON.parse(FILE))
  await page.see('Imported. 1 game matched, 1 not found here.')
  await page.see('Test game 1')
  await page.until('the choice to apply', async () => (await filled(page)) === 3)
  assert.equal(calls(page, 'putGamePictures').length, 0)
})

scenario('a file is imported for everyone', () => world(), async (page) => {
  await page.click('radio', EVERYONE)
  await importFile(page, FILE)
  assert.deepEqual((await page.called('putGamePictures')).body, JSON.parse(FILE))
  await page.see('Imported for everyone. 1 game matched, 1 not found here.')
  await page.until('the server’s choice to show', async () => (await filled(page)) === 3)
})

scenario('a file that is not a .wittyplay file, is too big, or is refused is said', () => world({ more: { checkGamePictures: problem(400, 'PLAY400', 'That file has a mistake in it.') } }), async (page) => {
  await page.see('Every game')
  await importFile(page, 'not json')
  await page.see('That isn’t a .wittyplay file: it isn’t JSON.')
  await importFile(page, JSON.stringify({ wittyplay: 2 }))
  await page.see('That file was made for a newer version of WittyPlay.')
  await importFile(page, JSON.stringify({ wittyplay: 1, name: 'x'.repeat(70000) }))
  await page.see('That file is too big')
  assert.equal(calls(page, 'checkGamePictures').length, 0)
  await importFile(page, FILE)
  await page.see('That file has a mistake in it.')
})

scenario('brand logos are turned on only after the warning is confirmed, show their credits, and are turned off', () => world(), async (page) => {
  await page.click('switch', 'Download and show brand logos')
  await page.see('Before brand logos are downloaded')
  for (const w of WARNING) await page.see(w)
  await page.click('button', 'Cancel')
  await page.gone('Before brand logos are downloaded')
  assert.equal(calls(page, 'putBrandLogos').length, 0)
  await page.click('switch', 'Download and show brand logos')
  await page.click('button', 'I understand: turn them on')
  assert.deepEqual((await page.called('putBrandLogos')).body, { enabled: true, accepted: true })
  await page.see('Brand logos are on. The server is fetching them now.')
  await page.see('Credits')
  await page.see('A free licence, by A. Drawer.')
  await page.see('Source')
  assert.deepEqual((await page.called('getBrandLogoImage')).path, { id: '9' })
  await page.until('the logo to be drawn', () => page.eval("!!document.querySelector('.gpic-credit-logo img')?.naturalWidth"))
  await page.click('switch', 'Download and show brand logos')
  assert.deepEqual((await page.called('putBrandLogos', { nth: 1 })).body, { enabled: false, accepted: false })
  await page.see('Brand logos are off.')
  await page.gone('Credits')
})

scenario('downloaded logos are removed after asking', () => world({ logos: true }), async (page) => {
  await page.see('Credits')
  await page.click('button', 'Remove downloaded logos')
  await page.see('Remove downloaded logos?')
  await page.click('button', 'Cancel')
  await page.gone('Remove downloaded logos?')
  assert.equal(calls(page, 'deleteBrandLogos').length, 0)
  await page.click('button', 'Remove downloaded logos')
  await page.click('button', 'Remove')
  await page.called('deleteBrandLogos')
  await page.see('Removed 3 logos.')
})

scenario('someone else chooses only for themselves, and sees no logo controls', () => world({ admin: false }), async (page) => {
  await page.see('Every game')
  await page.settled()
  assert.equal((await page.all('radio', EVERYONE)).length, 0)
  assert.equal((await page.all('switch', 'Download and show brand logos')).length, 0)
  await page.gone('Brand logos')
})

scenario('someone else still sees the credits once logos are on', () => world({ admin: false, logos: true }), async (page) => {
  await page.see('Credits')
  await page.see('A. Drawer')
  assert.equal((await page.all('button', 'Remove downloaded logos')).length, 0)
})
