// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Refreshing every game's details from the games home, and asking again while it's still going (PLAY-565).
import assert from 'node:assert/strict'
import { reply, scenario } from './driver.mjs'
import { everyView } from './fixtures/views.mjs'
import { gamePage, routes } from './fixtures/library.mjs'

const state = (more = {}) => ({ games: 10, waiting: 0, later: 0, pictures: 0, running: false, native: 0, english: 0, logos: 0, since: 0, ...more })
const going = state({ waiting: 7, running: true, since: 1_790_000_000 })
const home = (more) => () => ({ view: 'games', params: { library: '7' }, routes: { ...everyView('games').routes, ...routes(), ...gamePage, ...more } })
// Nothing is going when the page is drawn, and something is once it was asked for.
const answering = (answer) => {
  let asked = false
  return { getLibraryRefresh: () => (asked ? going : state()), refreshLibraryDetails: () => { asked = true; return answer } }
}
const ask = async (page) => {
  await page.settled()
  await page.click('button', 'Refresh game details')
  await page.click('button', 'Refresh game details', { within: ['alertdialog', 'Refresh every game’s details?'] })
}

// Someone else, or another tab, started it after this page was drawn.
scenario('asking to refresh a library that is still being refreshed says how far that has got', home(answering({ ...going, started: false })), async (page) => {
  await ask(page)
  assert.match(JSON.stringify(await page.askedFor('notify')), /Still refreshing\. Looking up 3 of 10/)
  await page.called('refreshLibraryDetails')
})

scenario('a refresh that starts says how many games are looked up', home(answering(reply(202, { ...state({ waiting: 10, running: true, since: 1_790_000_000 }), started: true }))), async (page) => {
  await ask(page)
  assert.match(JSON.stringify(await page.askedFor('notify')), /Looking up 10 games again/)
  await page.see('Looking up 3 of 10')
})
