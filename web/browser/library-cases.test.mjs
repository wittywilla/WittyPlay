// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How games are drawn in the library: in their case or cartridge (the console's own drawing), or box art fitted or filled, as the
// server and the person chose.
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { chooseGame, closeTip, routes } from './fixtures/library.mjs'

const lib = (more = {}) => () => ({ view: 'games', params: { path: '/wittyplay/library' }, routes: routes(more) })

// What each game's tile draws, by its title.
const tiles = (page) => page.eval(`Object.fromEntries([...document.querySelectorAll('.wpl-games .wpl-game')].map((g) => [g.querySelector('.wpl-game-name').textContent.replace('Test game ', ''), {
  style: g.querySelector('[data-case]')?.getAttribute('data-case') ?? null,
  drawing: g.querySelector('svg.gcase-body')?.querySelectorAll('rect, path, circle, polygon').length ?? 0,
  fit: !!g.querySelector('.gpic-fit'),
  title: g.querySelector('.gcase-title')?.textContent ?? null,
  pictures: [...g.querySelectorAll('img')].map((i) => i.getAttribute('src')),
}]))`)
const tilesWhen = async (page, what, ok) => {
  let t
  await page.until(what, async () => { t = await tiles(page); return Object.keys(t).length === 6 && ok(t) }).catch((e) => { e.message += `\n${JSON.stringify(t)}`; throw e })
  return t
}

scenario('each game stands in its console’s own case or cartridge, with its box art on the label', lib(), async (page) => {
  await closeTip(page)
  const t = await tilesWhen(page, 'the cases with their art', (t) => Object.values(t).every((x) => x.style && x.pictures.some((p) => p.includes('/api/items/'))))
  assert.deepEqual(Object.fromEntries(Object.entries(t).map(([k, v]) => [k, v.style])), { Apple: 'cart-nes', Birch: 'cart-nes', Cedar: 'cart-pocket', Dune: 'cart-pocket', Elm: 'cart-super', Fern: 'case-jewel' })
  for (const [k, v] of Object.entries(t)) assert.ok(v.drawing > 1, `${k} has a drawing around its art`)
  assert.match(t.Apple.pictures[0], /\/api\/items\/301\/image/)
})

scenario('the server’s choices: filled box art, or fitted', lib({ getGamePictures: { server: { default: { picture: 'filled' }, consoles: { gb: { picture: 'fitted' } } } } }), async (page) => {
  await closeTip(page)
  const t = await tilesWhen(page, 'filled and fitted art', (t) => !t.Apple.style && t.Cedar.fit && t.Apple.pictures.length === 1)
  assert.deepEqual([t.Apple.style, t.Apple.fit, t.Birch.fit, t.Elm.fit], [null, false, false, false])
  assert.match(t.Apple.pictures[0], /\/api\/items\/301\/image/)
  // Fitted: the whole picture over a blurred copy of itself.
  assert.equal(t.Cedar.pictures.length, 2)
  assert.equal(t.Cedar.style, null)
})

scenario('the server’s choices for a console and for one game: the case, and the name on the label', lib({
  getGamePictures: { server: { consoles: { gb: { case: 'box-small' } } }, games: { 301: { case: 'case-keep', label: 'title' } } },
}), async (page) => {
  await closeTip(page)
  const t = await tilesWhen(page, 'the chosen cases', (t) => t.Apple.style === 'case-keep' && t.Cedar.style === 'box-small')
  assert.equal(t.Apple.title, 'Test game Apple')
  assert.equal(t.Birch.style, 'cart-nes')
  assert.equal(t.Birch.title, null)
  assert.equal(t.Dune.style, 'box-small')
})

scenario('a person chooses how one game is pictured, from every case style the module draws', lib(), async (page) => {
  await closeTip(page)
  await chooseGame(page, 'Test game Apple, 1987')
  await page.click('button', 'Picture style')
  const dialog = await page.find('dialog', /How Test game Apple is pictured/)
  assert.ok(dialog)
  await page.click('button', 'Show every style')
  const samples = () => page.eval(`[...document.querySelectorAll('[role=dialog] .gpic-choice-art [data-case]')].map((c) => ({ id: c.getAttribute('data-case'), shapes: c.querySelector('svg.gcase-body').querySelectorAll('rect, path, circle, polygon').length }))`)
  await page.until('every style drawn', async () => (await samples()).length === 195)
  const all = await samples()
  assert.equal(new Set(all.map((s) => s.id)).size, 195, 'each style once')
  assert.deepEqual(all.filter((s) => s.shapes < 1), [], 'every style has a drawing')
  await page.click('radio', /^DVD case$/)
  await page.until('the game in it', async () => (await tiles(page)).Apple.style === 'case-keep')
  assert.equal((await tiles(page)).Birch.style, 'cart-nes', 'only this game changed')
  await page.click('radio', /^Box art fitted/)
  await page.until('its art fitted', async () => { const a = (await tiles(page)).Apple; return a.fit && !a.style })
  await page.click('button', 'Back to as before')
  await page.until('as before', async () => (await tiles(page)).Apple.style === 'cart-nes')
  await page.click('button', 'Done')
  await page.none('dialog')
})

scenario('a console’s downloaded logo is put on its cases when an administrator turned logos on', lib({
  getBrandLogos: { enabled: true, warning: [], logos: { gb: { id: 9, version: 2, opaque: false, name: 'Test console B' } } },
  getBrandLogoImage: { contentType: 'image/png', base64: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M/wHwAF/gL+pRdC0gAAAABJRU5ErkJggg==' },
}), async (page) => {
  await closeTip(page)
  await page.until('the logo on both of its games', async () => (await page.eval("document.querySelectorAll('.wpl-games .gcase-brand img').length")) === 2)
  assert.equal(await page.eval("[...document.querySelectorAll('.wpl-games .gcase-brand')].every((b) => b.closest('[data-case]').dataset.case === 'cart-pocket')"), true, 'only that console’s')
  const call = await page.called('getBrandLogoImage')
  assert.deepEqual([String(call.path.id), call.query.variant, String(call.query.v)], ['9', 'white', '2'])
})
