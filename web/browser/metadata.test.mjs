// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The metadata view (PLAY-635): the sources, their order, on and off, their keys, tests and looking every game up again.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { metaStatus, sources } from './fixtures/admin.mjs'

/** The routes, over the list of sources as the module keeps it. */
function world(more = {}) {
  let list = sources()
  const secrets = {}
  return {
    view: 'metadata',
    routes: {
      listGameLibraries: [],
      getGameMetaStatus: metaStatus({ total: 6, matched: 4, byChecksum: 3, pending: 2, consoles: { nes: { total: 4, matched: 3, byChecksum: 2 }, gb: { total: 2, matched: 1, byChecksum: 1 } } }),
      getGameMetaSources: () => ({ sources: list }),
      putGameMetaSources: ({ body }) => {
        list = body.sources.map((s) => ({ ...list.find((x) => x.id === s.id), on: s.on }))
        return { sources: list }
      },
      putGameSecret: ({ path, body }) => {
        secrets[path.name] = body.value
        list = list.map((s) => (s.fields.some((f) => f.setting === path.name)
          ? { ...s, saved: s.fields.map((f) => f.setting).filter((n) => secrets[n] ?? s.saved.includes(n)).filter((n) => secrets[n] !== '') }
          : s)).map((s) => ({ ...s, ready: s.fields.every((f) => f.hint || s.saved.includes(f.setting)) }))
        return {}
      },
      testGameMetaSource: ({ body }) => (body.fields.tgdbKey === 'wrong' ? { ok: false, error: "The service didn't accept these details." } : { ok: true, message: 'It works.' }),
      refetchGameMeta: {},
      ...more,
    },
  }
}

const NAMES = ['IGDB', 'ScreenScraper', 'libretro database', 'libretro thumbnails', 'Wikidata and Wikipedia', 'RAWG', 'TheGamesDB', 'RetroAchievements']
const rowNames = (page) => page.eval("[...document.querySelectorAll('.gm-source-head b')].map((b) => b.textContent)")
const row = (page, name) => page.eval(`[...document.querySelectorAll('.gm-source')].find((li) => li.querySelector('b').textContent === ${JSON.stringify(name)}).innerText`)

scenario('every source is listed with what it costs, sends and gives, and how the lookup is going', () => world(), async (page) => {
  await page.see('Video games')
  await page.see('Game metadata')
  await page.until('the sources', async () => (await rowNames(page)).length === 8)
  assert.deepEqual(await rowNames(page), NAMES)
  assert.match(await row(page, 'IGDB'), /Needs a key[\s\S]*Free for non-commercial use/)
  assert.match(await row(page, 'libretro database'), /No API key needed/)
  assert.match(await row(page, 'RAWG'), /Key saved/)
  // What it sends and its limits, in full once opened.
  await page.eval("document.querySelectorAll('.gm-source details').forEach((d) => (d.open = true))")
  const ss = await row(page, 'ScreenScraper')
  assert.match(ss, /Sends\s*Game names and console names\./)
  assert.match(ss, /Used 12 of 1,000 today/)
  assert.match(ss, /Licence\s*A made-up licence\./)
  assert.match(ss, /Gives\s*cover, description\./)
  await page.see('2 still to look up.')
  await page.see('By exact file')
  assert.match(await page.eval("document.querySelector('.gm-tally tbody').innerText"), /NES\s+4\s+3\s+2[\s\S]*GB\s+2\s+1\s+1/)
})

scenario('a source is switched off and on, and the whole list is sent in its order', () => world(), async (page) => {
  await page.click('switch', 'RAWG on')
  const off = await page.called('putGameMetaSources')
  assert.deepEqual(off.body.sources.map((s) => s.id), ['igdb', 'screenscraper', 'libretro', 'libretroart', 'wikidata', 'rawg', 'tgdb', 'retroachievements'])
  assert.deepEqual(off.body.sources.filter((s) => !s.on).map((s) => s.id), ['rawg'])
  await page.until('the row to be off', () => page.eval("[...document.querySelectorAll('.gm-source.off b')].some((b) => b.textContent === 'RAWG')"))
  await page.click('switch', 'RAWG on')
  const on = await page.called('putGameMetaSources', { nth: 1 })
  assert.ok(on.body.sources.every((s) => s.on))
  await page.until('no row off', () => page.eval("document.querySelectorAll('.gm-source.off').length === 0"))
})

scenario('the order is changed with sooner and later, and the ends cannot move further', () => world(), async (page) => {
  await page.see('RetroAchievements')
  assert.equal((await page.find('button', 'Believe IGDB sooner')).disabled, true)
  assert.equal((await page.find('button', 'Believe RetroAchievements later')).disabled, true)
  await page.click('button', 'Believe libretro database sooner')
  const first = await page.called('putGameMetaSources')
  assert.deepEqual(first.body.sources.slice(0, 3).map((s) => s.id), ['igdb', 'libretro', 'screenscraper'])
  await page.until('the new order', async () => (await rowNames(page))[1] === 'libretro database')
  await page.click('button', 'Believe IGDB later')
  const second = await page.called('putGameMetaSources', { nth: 1 })
  assert.deepEqual(second.body.sources.slice(0, 2).map((s) => s.id), ['libretro', 'igdb'])
  await page.until('the newer order', async () => (await rowNames(page))[0] === 'libretro database')
})

scenario('a change the server refuses is said and the list is read again', () => world({ putGameMetaSources: problem(500, 'PLAY500', 'It could not be kept.') }), async (page) => {
  await page.click('button', 'Believe libretro database sooner')
  await page.askedFor('notify')
  await page.called('getGameMetaSources', { nth: 1 })
  await page.until('the order as the server has it', async () => (await rowNames(page))[2] === 'libretro database')
})

scenario('a key is typed, tested, saved through the secrets route and never shown again', () => world(), async (page) => {
  await page.click('button', 'Add a key', { nth: 0 })
  await page.see('Sign in.')
  await page.see('Register an application.')
  assert.equal(await page.eval("[...document.querySelectorAll('.gm-key a')].map((a) => a.textContent).join()"), 'Get a key')
  assert.equal(await page.eval("document.querySelector('.gm-key a').href"), 'https://example.org/keys/igdb')
  assert.equal((await page.find('button', 'Test')).disabled, true)
  assert.equal((await page.find('button', 'Save key')).disabled, true)
  await page.type('textbox', 'Client ID', 'my-id')
  assert.equal((await page.find('button', 'Test')).disabled, true, 'both are needed to test')
  assert.equal(await page.eval("document.querySelectorAll('.gm-key input')[1].type"), 'password')
  await page.eval("(() => { const i = document.querySelectorAll('.gm-key input')[1]; i.focus() })()")
  await page.b.send('Input.insertText', { text: ' my-secret ' }, page.frame)
  await page.click('button', 'Test')
  const t = await page.called('testGameMetaSource')
  assert.deepEqual([t.path, t.body], [{ id: 'igdb' }, { fields: { igdbClientId: 'my-id', igdbClientSecret: 'my-secret' } }])
  await page.see('It works.')
  assert.equal(page.calls.filter((c) => c.op === 'putGameSecret').length, 0, 'a test saves nothing')
  await page.click('button', 'Save key')
  await page.called('putGameSecret', { nth: 1 })
  assert.deepEqual(page.calls.filter((c) => c.op === 'putGameSecret').map((c) => [c.path.name, c.body]), [['igdbClientId', { value: 'my-id' }], ['igdbClientSecret', { value: 'my-secret' }]])
  await page.askedFor('notify')
  await page.called('getGameMetaSources', { nth: 1 })
  await page.until('the row to say it is saved', async () => /Key saved/.test(await row(page, 'IGDB')))
  // Fields come back empty, saying only that something is saved.
  assert.deepEqual(await page.eval("[...document.querySelectorAll('.gm-key input')].map((i) => [i.value, i.placeholder])"), [['', 'Saved. Type to replace it'], ['', 'Saved. Type to replace it']])
  assert.ok(!(await page.text()).includes('my-secret'))
  await page.see('Change key')
})

scenario('a key that does not work is said to be wrong, and typing again clears the answer', () => world(), async (page) => {
  await page.click('button', 'Add a key', { nth: 2 })
  await page.type('textbox', 'API key', 'wrong')
  await page.click('button', 'Test')
  await page.see("The service didn't accept these details.")
  await page.type('textbox', 'API key', 'wrong2')
  await page.gone("The service didn't accept")
})

scenario('a saved key is removed, and each of its fields is emptied', () => world(), async (page) => {
  await page.click('button', 'Change key')
  assert.equal(await page.eval("document.querySelector('.gm-key input').placeholder"), 'Saved. Type to replace it')
  // A saved key can be tested without typing it again.
  await page.click('button', 'Test')
  assert.deepEqual((await page.called('testGameMetaSource')).body, { fields: {} })
  // The answer is drawn above the button, which moves it.
  await page.settled()
  await page.click('button', 'Remove key')
  const c = await page.called('putGameSecret')
  assert.deepEqual([c.path.name, c.body], ['rawgKey', { value: '' }])
  await page.askedFor('notify')
  await page.until('the row to need a key', async () => /Needs a key/.test(await row(page, 'RAWG')))
  await page.none('button', 'Remove key')
})

scenario('looking every game up again asks first', () => world(), async (page) => {
  await page.click('button', /Look up all again/)
  await page.see('Look up every game again?')
  await page.click('button', 'Cancel')
  await page.gone('Look up every game again?')
  assert.equal(page.calls.filter((c) => c.op === 'refetchGameMeta').length, 0)
  await page.click('button', /Look up all again/)
  await page.click('button', 'Look up all again', { within: [await page.eval("document.querySelector('.ui-dialog').getAttribute('role')"), 'Look up every game again?'] })
  await page.called('refetchGameMeta')
  await page.askedFor('notify')
})
