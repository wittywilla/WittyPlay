// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Console photos (PLAY-634): the notice first, turning them on, plain backgrounds, and turning them off.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { gamingRoutes } from './fixtures/store.mjs'

const NOTICE = 'Off until you turn it on. Then this server sends each console’s name away and downloads one photo, shown with its author and licence. Turning it off deletes them.'
const state = (more = {}) => ({ enabled: false, cutout: true, notice: NOTICE, source: 'Wikimedia Commons', changedAt: 0, wikidata: true, ...more })
/** The routes, keeping what is put as the module does. */
function photos(initial = {}) {
  const kept = state(initial)
  return { getConsolePhotos: () => ({ ...kept }), putConsolePhotos: ({ body }) => Object.assign(kept, body) && { ...kept } }
}
const open = (routes = photos(), more = {}) => () => ({ view: 'store', params: { section: 'console-photos' }, routes: { ...gamingRoutes(), ...routes }, ...more })
const puts = (page) => page.calls.filter((c) => c.op === 'putConsolePhotos').map((c) => c.body)

scenario('the notice says what is fetched and under which licence, before anything is turned on', open(), async (page) => {
  await page.see('What this fetches, from where, and the licence')
  await page.see(NOTICE)
  assert.equal((await page.find('switch', 'Download console photos from Wikimedia')).checked, false)
  await page.none('switch', 'Remove plain backgrounds')
  await page.settled()
  assert.deepEqual(puts(page), [], 'off until turned on')
})

scenario('turning them on shows the background choice, which is saved on its own', open(), async (page) => {
  await page.click('switch', 'Download console photos from Wikimedia')
  await page.see('Console photos are on. Each is downloaded the first time the Consoles page shows it.')
  await page.click('switch', 'Remove plain backgrounds')
  await page.see('Console photos are shown as they were downloaded.')
  await page.click('switch', 'Remove plain backgrounds')
  await page.see('Plain backgrounds are taken away from console photos.')
  assert.deepEqual(puts(page), [{ enabled: true }, { cutout: false }, { cutout: true }])
})

scenario('turning them off asks first, and Cancel keeps them', open(photos({ enabled: true })), async (page) => {
  await page.click('switch', 'Download console photos from Wikimedia')
  await page.see('Every console photo downloaded to this server is deleted.')
  await page.click('button', 'Cancel', { within: ['alertdialog', 'Turn off console photos?'] })
  await page.none('alertdialog', 'Turn off console photos?')
  assert.deepEqual(puts(page), [])
  await page.click('switch', 'Download console photos from Wikimedia')
  await page.click('button', 'Turn off', { within: ['alertdialog', 'Turn off console photos?'] })
  await page.see('Console photos are off, and the ones downloaded are deleted.')
  assert.deepEqual(puts(page), [{ enabled: false }])
  await page.none('switch', 'Remove plain backgrounds')
})

scenario('photos that cannot be found because Wikidata is off say so', open(photos({ enabled: true, wikidata: false })), async (page) => {
  await page.see('Console photos are found through Wikidata, which is off')
})

scenario('a refusal is said and the switch stays off', open({ getConsolePhotos: state(), putConsolePhotos: () => problem(403, 'PLAY403', 'only an administrator can do that') }), async (page) => {
  await page.click('switch', 'Download console photos from Wikimedia')
  await page.see('only an administrator can do that')
  assert.equal((await page.find('switch', 'Download console photos from Wikimedia')).checked, false)
})

scenario('someone who is not an administrator is not offered it', open(photos(), { admin: false }), async (page) => {
  await page.see('What this server plays')
  await page.gone('Console photos from Wikimedia')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'getConsolePhotos').length, 0)
})
