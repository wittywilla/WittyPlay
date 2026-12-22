// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Every view of witty.json opens and draws something, has no origin, reaches nothing itself, has no
// inline script and plays no sound.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { scenario } from './driver.mjs'
import { playing } from './fixtures/player.mjs'
import { everyView } from './fixtures/views.mjs'

const { views } = JSON.parse(readFileSync(new URL('../../witty.json', import.meta.url), 'utf8'))

for (const name of Object.keys(views)) {
  // The player starts a game by itself, so it is given one to stream.
  scenario(`the ${name} view opens under its content rules`, () => (name === 'player' ? playing() : everyView(name)), async (page) => {
    await page.until('something drawn', async () => (await page.text()).trim().length > 0)
    await page.settled()
    assert.equal(await page.eval('origin'), 'null', 'a view has no origin')
    assert.equal(await page.eval("document.querySelectorAll('script:not([src])').length"), 0, 'no inline script')
    assert.equal(await page.eval("[...document.querySelectorAll('audio, video')].filter((m) => !m.muted).length"), 0, 'every media element is muted')
    assert.deepEqual(page.session.errors, [])
    // Refused on purpose, so what the browser logs for it is not the page's error.
    assert.equal(await page.eval("fetch('/api/getMe', { method: 'POST' }).then(() => 'let in', () => 'refused')"), 'refused', 'a view reaches nothing itself')
    await page.settled()
    page.session.errors.length = 0
  })
}

scenario('a first launch asks which buttons to show, and Continue closes it', () => ({ ...everyView('games'), params: {}, firstLaunch: true }), async (page) => {
  await page.see('Which buttons should we show?')
  await page.click('radio', /^Keyboard/)
  await page.click('button', /Continue$/)
  await page.gone('Which buttons should we show?')
  await page.click('button', /Got it$/)
  await page.none('dialog')
})
