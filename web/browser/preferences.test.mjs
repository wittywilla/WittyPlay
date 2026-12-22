// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// My game settings (the preferences view): how games are named (PLAY-638), the layout, tabs and buttons (PLAY-641) and the
// game settings. Each choice is also read back the way the games view draws with it, from what the host keeps for the person.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { clean, open, person, problem, scenario } from './driver.mjs'
import { settingsSchema, settingsStore } from './fixtures/admin.mjs'
import { GAMES } from './fixtures/common.mjs'
import { everyView } from './fixtures/views.mjs'

const NAMES = { romanized: 'Witty no Tabi', native: 'ウィッティの旅', english: 'Witty’s Trip' }

function world({ choices, admin = true, params, more = {} } = {}) {
  const store = settingsStore()
  return {
    view: 'preferences',
    admin,
    params,
    choices,
    routes: { ...everyView('preferences').routes, getGameSettingsSchema: settingsSchema(), getGameSettings: store.get, putGameSettings: store.put, ...more },
  }
}

/** The games view over one game that is known by three names. */
function games({ choices, path = '/wittyplay/library/7' } = {}) {
  const named = [{ ...GAMES[0], titles: NAMES }, ...GAMES.slice(1)]
  return {
    view: 'games',
    params: { path },
    choices,
    routes: { ...everyView('games').routes, listGames: { items: named, total: named.length } },
  }
}

const kept = async (page, key) => page.kept(key) ?? null
const keeps = (page, key, want) => page.until(`${key} to be kept`, async () => JSON.stringify(await kept(page, key)) === JSON.stringify(want))
const radio = (page, group, name) => page.click('radio', name, { within: ['radiogroup', group] })

scenario('the page has each part once', () => world(), async (page) => {
  for (const t of ['My game settings', 'Game titles', 'When you choose a game', 'Layout', 'Tabs', 'Buttons shown in WittyPlay', 'Settings for']) await page.see(t)
  assert.deepEqual(await page.eval("[...document.querySelectorAll('h2')].map((h) => h.textContent).filter((t) => t === 'Game titles')"), ['Game titles'])
})

// ---- game titles ----

const sample = (page) => page.eval("document.querySelector('.game-title-sample.big').getAttribute('aria-label')")

scenario('titles are Romanized at first, each choice shows an example and is kept', () => world(), async (page) => {
  await page.see('In Latin letters, as listed')
  assert.equal(await sample(page), 'For example, Witty no Daibouken')
  assert.equal(await kept(page, 'gameTitles'), null)
  await radio(page, 'Game titles', 'Original')
  await keeps(page, 'gameTitles', 'native')
  assert.equal(await sample(page), 'For example, ウィッティの大冒険')
  await radio(page, 'Game titles', 'English')
  await keeps(page, 'gameTitles', 'english')
  assert.equal(await sample(page), 'For example, Witty’s Great Adventure'.replace('’', "'"))
  await radio(page, 'Game titles', 'Both')
  await keeps(page, 'gameTitles', 'both')
  assert.equal(await sample(page), 'For example, ウィッティの大冒険 (Witty\'s Great Adventure)')
  await radio(page, 'Game titles', 'Romanized')
  await keeps(page, 'gameTitles', null)
})

const WRITTEN = { romanized: NAMES.romanized, native: NAMES.native, english: NAMES.english, both: NAMES.native + NAMES.english }

for (const [pref, written] of Object.entries(WRITTEN)) {
  scenario(`with titles ${pref}, the library writes a game’s name that way, on its card and in its label`, () => games({ choices: pref === 'romanized' ? {} : { gameTitles: pref } }), async (page) => {
    await page.until('the game’s card', () => page.eval("!!document.querySelector('.wpl-game-name')"))
    assert.equal(await page.eval("document.querySelector('.wpl-game-name').textContent"), written)
    const label = await page.eval("document.querySelector('.wpl-game').getAttribute('aria-label')")
    assert.ok(label.startsWith(pref === 'both' ? `${NAMES.native} (${NAMES.english})` : written), label)
    // A game with no other names keeps its title.
    assert.equal(await page.eval("document.querySelectorAll('.wpl-game-name')[1].textContent"), 'Test game 2')
  })
}

// ---- layout, tabs and buttons ----

scenario('the layout, what choosing a game does and the buttons drawn are chosen and kept', () => world(), async (page) => {
  await radio(page, 'Layout', /^List/)
  await keeps(page, 'wittyplayLayout', 'list')
  await radio(page, 'Layout', /^Grid/)
  await keeps(page, 'wittyplayLayout', 'grid')
  await radio(page, 'When you choose a game', /^Start playing/)
  await keeps(page, 'wittyplayOpen', 'play')
  // The third set of buttons, by its place: the view's own words name its maker.
  await page.click('radio', undefined, { within: ['radiogroup', 'Buttons shown in WittyPlay'], nth: 2 })
  await keeps(page, 'wittyplayButtons', 'playstation')
  await page.until('it to be chosen', () => page.eval("document.querySelector('[data-pads=playstation]').getAttribute('aria-checked') === 'true'"))
})

for (const layout of ['shelf', 'grid', 'list']) {
  scenario(`the library is drawn as the ${layout} layout chosen`, () => games({ choices: { wittyplayLayout: layout } }), async (page) => {
    await page.until('the games', () => page.eval(`!!document.querySelector('.wpl-line.layout-${layout}')`))
  })
}

const tabNames = (page) => page.eval("[...document.querySelectorAll('.wplay-tabs-setting li b')].map((b) => b.textContent)")
const ALL_TABS = ['Recent', 'Consoles', 'All games', 'Classics', 'Together', 'Memories', 'Discover']

scenario('tabs are put in an order and hidden, and Recent cannot be hidden', () => world(), async (page) => {
  await page.see('Tabs')
  assert.deepEqual(await tabNames(page), ALL_TABS)
  assert.equal((await page.find('button', 'Show Recent')).disabled, true)
  assert.equal((await page.find('button', 'Move Recent up')).disabled, true)
  assert.equal((await page.find('button', 'Move Discover down')).disabled, true)
  await page.click('button', 'Move All games up')
  await page.until('the new order', async () => (await tabNames(page))[1] === 'All games')
  await page.click('button', 'Show Memories')
  await page.until('it to be hidden', () => page.eval("document.querySelector('[aria-label=\"Show Memories\"]').textContent === 'Hidden'"))
  const pref = await kept(page, 'wittyplayTabs')
  assert.deepEqual(pref.order.slice(0, 3), ['recent', 'all', 'consoles'])
  assert.deepEqual(pref.hidden, ['memories'])
  await page.click('button', 'Show Memories')
  await page.until('it to be shown again', async () => (await kept(page, 'wittyplayTabs')).hidden.length === 0)
})

scenario('the games view shows its tabs in that order, without the hidden ones', () => games({ path: '/wittyplay/library', choices: { wittyplayTabs: { order: ['recent', 'all', 'consoles'], hidden: ['memories', 'discover'] } } }), async (page) => {
  await page.until('the tabs', () => page.eval("!!document.querySelector('nav[aria-label=Views] a')"))
  const shown = await page.eval("[...document.querySelectorAll('nav[aria-label=Views] a')].map((a) => a.textContent)")
  assert.deepEqual(shown, ['Recent', 'All games', 'Consoles', 'Classics', 'Together'])
})

// ---- the choices follow the person ----

/** Opens a view as `who`, uses it, checks that nothing broke, and closes it. */
async function visit(who, options, use) {
  const page = await open({ ...options, person: who })
  try {
    await page.settled()
    await use(page)
    await page.settled()
    clean(page)
  } finally {
    await page.done()
  }
}

const firstName = (page) => page.until('the game’s card', () => page.eval("document.querySelector('.wpl-game-name')?.textContent"))
const layoutDrawn = (page, layout) => page.until(`the ${layout}`, () => page.eval(`!!document.querySelector('.wpl-line.layout-${layout}')`))
const tabsDrawn = async (page) => {
  await page.until('the tabs', () => page.eval("!!document.querySelector('nav[aria-label=Views] a')"))
  return page.eval("[...document.querySelectorAll('nav[aria-label=Views] a')].map((a) => a.textContent)")
}

test('what is chosen in My game settings is how the games view draws for that person, and nobody else', { timeout: 90_000 }, async () => {
  const alex = person()
  await visit(alex, world(), async (page) => {
    await radio(page, 'Game titles', 'Original')
    await radio(page, 'Layout', /^List/)
    await page.click('button', 'Show Memories')
    await keeps(page, 'gameTitles', 'native')
    await keeps(page, 'wittyplayLayout', 'list')
    await page.until('the tab to be hidden', () => page.kept('wittyplayTabs')?.hidden.includes('memories'))
  })
  await visit(alex, games(), async (page) => {
    assert.equal(await firstName(page), NAMES.native)
    await layoutDrawn(page, 'list')
  })
  await visit(alex, games({ path: '/wittyplay/library' }), async (page) => {
    assert.ok(!(await tabsDrawn(page)).includes('Memories'))
  })
  await visit(person({ id: '2', name: 'Sam' }), games(), async (page) => {
    assert.equal(await firstName(page), NAMES.romanized)
  })
})

test('a choice made in the games view is there the next time, and in My game settings', { timeout: 90_000 }, async () => {
  const alex = person()
  const panel = (page) => page.find('button', 'Details panel')
  await visit(alex, games(), async (page) => {
    assert.equal((await panel(page)).pressed, true)
    await page.click('button', 'Details panel')
    await keeps(page, 'wittyplayLibraryPanel', false)
  })
  await visit(alex, games(), async (page) => assert.equal((await panel(page)).pressed, false))
})

scenario('a view that is looked at again reads what another view changed', () => games(), async (page) => {
  assert.equal(await firstName(page), NAMES.romanized)
  page.session.person.storage.set('gameTitles', 'native')
  await page.emit('visibility', { visible: true })
  await page.until('the other name', async () => (await firstName(page)) === NAMES.native)
})

// ---- the game settings ----

const puts = (page, nth) => page.called('putGameSettings', { nth }).then((c) => c.body)

scenario('the shortcut buttons on screen are off until turned on', () => world(), async (page) => {
  await page.click('tab', 'Shortcuts')
  await page.see('Fast-forward, rewind, quick save and quick load')
  assert.equal(await page.eval("document.querySelector('input[aria-label=\"Shortcut buttons on screen\"]').checked"), false)
  await page.click('checkbox', 'Shortcut buttons on screen')
  assert.deepEqual(await puts(page, 0), { level: 'person', settings: { 'hotkeys.touchBar': true }, coreOptions: {} })
  await page.see('Set for all your games')
  await page.click('button', /^Reset this for/)
  assert.deepEqual(await puts(page, 1), { level: 'person', settings: { 'hotkeys.touchBar': null }, coreOptions: {} })
})

scenario('a setting is changed for every game, then for one console, then for everyone', () => world(), async (page) => {
  await page.click('tab', 'Saves')
  await page.click('button', /^When a game starts: Ask/)
  assert.deepEqual(await puts(page, 0), { level: 'person', settings: { 'states.resume': 'resume' }, coreOptions: {} })
  await page.click('button', 'A', { within: ['group', 'Settings for'] })
  await page.called('getGameSettings', { where: (c) => c.query.console === 'nes' })
  await page.click('button', /^When a game starts: Carry on/)
  assert.deepEqual(await puts(page, 1), { level: 'console', console: 'nes', settings: { 'states.resume': 'fresh' }, coreOptions: {} })
  await page.click('button', 'Everyone')
  await page.see('all A games has its own value, which wins')
  await page.click('button', /^When a game starts:/)
  assert.deepEqual(await puts(page, 2), { level: 'server', console: 'nes', settings: { 'states.resume': 'ask' }, coreOptions: {} })
})

scenario('someone else is not offered everyone’s levels', () => world({ admin: false }), async (page) => {
  await page.click('button', 'A', { within: ['group', 'Settings for'] })
  await page.see('Changes apply to')
  assert.deepEqual(await page.eval("[...document.querySelectorAll('.wp-levels button')].map((b) => b.textContent)"), ['All A games', 'All my games'])
})

scenario('opened for a console, its settings are shown and changed', () => world({ params: { path: '/?console=nes' } }), async (page) => {
  await page.called('getGameSettings', { where: (c) => c.query.console === 'nes' })
  await page.click('button', /^Shape: As the game says/)
  assert.deepEqual(await puts(page, 0), { level: 'console', console: 'nes', settings: { 'display.aspect': 'square' }, coreOptions: {} })
})

scenario('a look to start from sets its settings at once', () => world(), async (page) => {
  await page.click('button', 'Crisp')
  assert.deepEqual(await puts(page, 0), { level: 'person', settings: { 'display.integer': true }, coreOptions: {} })
  await page.until('it to be on', () => page.eval("document.querySelector('input[aria-label=\"Whole-number scaling\"]').checked"))
})

scenario('a change the server refuses is said, and shown as the server has it', () => world({ more: { putGameSettings: problem(500, 'PLAY500', 'It could not be kept.') } }), async (page) => {
  await page.click('checkbox', 'Whole-number scaling')
  const said = await page.askedFor('notify')
  assert.match(said.text, /could not be kept/)
  await page.until('it to be off again', () => page.eval("!document.querySelector('input[aria-label=\"Whole-number scaling\"]').checked"))
})
