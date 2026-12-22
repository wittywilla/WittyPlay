// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The setup view (the first run's games step): what is held already, the choices, and Continue and Back.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { consolePhotos, performance, pictureStore, sources } from './fixtures/admin.mjs'
import { console_, LIBRARIES } from './fixtures/common.mjs'
import { everyView } from './fixtures/views.mjs'

function world({ libraries = LIBRARIES, counts = [['nes', 'A', 1200], ['gb', 'B', 3]], server = {}, more = {} } = {}) {
  let perf = performance()
  let photos = consolePhotos()
  return {
    view: 'setup',
    routes: {
      ...everyView('setup').routes,
      ...pictureStore({ server }).routes,
      listGameLibraries: libraries,
      listGameConsoles: counts.map(([id, short, count]) => console_(id, `Test console ${short}`, short, { count })),
      getGamesScanning: { scanning: [] },
      getGameMetaSources: { sources: sources() },
      putGameSecret: {},
      testGameMetaSource: { ok: true, message: 'It works.' },
      listPerformanceProfiles: () => perf,
      putPerformanceProfile: ({ path }) => (perf = performance(path.id)),
      getConsolePhotos: () => photos,
      putConsolePhotos: ({ body }) => (photos = { ...photos, ...body }),
      ...more,
    },
  }
}

const calls = (page, op) => page.calls.filter((c) => c.op === op)
const closed = (page) => page.asked.filter((a) => a.method === 'close')

scenario('the libraries held are counted by console', () => world(), async (page) => {
  await page.see('Your games')
  await page.see('Games: 1,203 games for 2 consoles (A 1,200, B 3)')
  assert.deepEqual((await page.called('listGameConsoles')).query, { library: '7' })
  await page.click('button', 'Add another folder')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'libraries' })
})

scenario('with no games library, one can be added', () => world({ libraries: [] }), async (page) => {
  await page.see('You haven’t added a games folder yet.')
  await page.click('button', 'Add one')
  assert.deepEqual(await page.askedFor('navigate'), { page: 'libraries' })
})

scenario('a library with nothing in it says so', () => world({ counts: [] }), async (page) => {
  await page.see('Games: no games found in it yet')
})

scenario('Back closes the step with nothing done and saves nothing', () => world(), async (page) => {
  await page.see('Your games')
  await page.click('button', 'Back')
  const c = await page.askedFor('close')
  assert.ok(!c?.done && !c?.result?.done, JSON.stringify(c))
  assert.equal(calls(page, 'putGamePictures').length + calls(page, 'putGameSecret').length, 0)
})

scenario('Continue keeps the server’s other choices, sets how games look and closes as done', () => world({ server: { consoles: { gb: { label: 'title' } } } }), async (page) => {
  await page.see('How your games look')
  await page.click('button', 'Continue')
  const put = await page.called('putGamePictures')
  assert.deepEqual(put.body, { consoles: { gb: { label: 'title' } }, wittyplay: 1, default: { picture: 'case' } })
  assert.match(JSON.stringify(await page.askedFor('close')), /"done":true/)
  assert.equal(calls(page, 'putGameSecret').length, 0)
})

scenario('the pictures chosen here are what is set for everyone', () => world(), async (page) => {
  await page.click('radio', /^At an angle/, { within: ['radiogroup', 'Cartridges and cards'] })
  await page.click('button', 'Continue')
  assert.equal((await page.called('putGamePictures')).body.default.cases['cart-8bit'], 'cart-nes-angled')
})

scenario('with box art filled there are no cases to choose, and that is what is set', () => world(), async (page) => {
  await page.click('radio', /^Box art filled/)
  await page.gone('Cartridges and cards')
  await page.click('button', 'Continue')
  assert.deepEqual((await page.called('putGamePictures')).body.default, { picture: 'filled' })
})

scenario('keys typed here are tested, and saved on Continue', () => world(), async (page) => {
  await page.see('More details, if you want them')
  await page.click('button', /^RAWG/)
  await page.type('textbox', 'API key', ' abc ')
  await page.click('button', 'Test')
  const t = await page.called('testGameMetaSource')
  assert.deepEqual([t.path, t.body], [{ id: 'rawg' }, { fields: { rawgKey: 'abc' } }])
  await page.see('It works.')
  await page.click('button', 'Continue')
  const c = await page.called('putGameSecret')
  assert.deepEqual([c.path, c.body], [{ name: 'rawgKey' }, { value: 'abc' }])
  await page.askedFor('close')
})

scenario('Continue still moves on when something cannot be saved', () => world({ more: { putGamePictures: problem(500, 'PLAY500', 'It could not be kept.') } }), async (page) => {
  await page.see('How your games look')
  await page.click('button', 'Continue')
  await page.called('putGamePictures')
  assert.match(JSON.stringify(await page.askedFor('close')), /"done":true/)
})

scenario('game titles are chosen for the person', () => world(), async (page) => {
  await page.see('Game titles')
  await page.click('radio', /In the game’s own script/)
  await page.until('it to be chosen', () => page.eval("[...document.querySelectorAll('[role=radio][aria-checked=true]')].some((r) => r.textContent.includes('In the game’s own script'))"))
})

scenario('how strong the server is, and console photos, are chosen at once', () => world(), async (page) => {
  await page.see('Suggested for this server: Balanced. 8 processor threads.')
  await page.click('radio', /^Light/)
  assert.deepEqual((await page.called('putPerformanceProfile')).path, { id: 'light' })
  await page.see('Light is what every emulator starts with now.')
  await page.click('switch', /Download console photos from Wikimedia/)
  assert.deepEqual((await page.called('putConsolePhotos')).body, { enabled: true })
  await page.see('Console photos are on.')
  await page.click('switch', /Remove plain backgrounds/)
  assert.deepEqual((await page.called('putConsolePhotos', { nth: 1 })).body, { cutout: true })
  await page.click('switch', /Download console photos from Wikimedia/)
  await page.see('Turn off console photos?')
  await page.click('button', 'Turn off')
  assert.deepEqual((await page.called('putConsolePhotos', { nth: 2 })).body, { enabled: false })
})

scenario('My game settings is opened from the performance words', () => world(), async (page) => {
  await page.click('link', 'My game settings')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'preferences' })
})
