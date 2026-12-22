// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// One made-up game's page: what each route the page calls answers, in the shape the module's handlers give
// (crates/wittyplay/src/api). Nothing here names a real game, console or company.
import { CONSOLES, GAMES, console_ } from './common.mjs'
import { scenario as anyScenario } from '../driver.mjs'
import { everyView } from './views.mjs'

export const ITEM = {
  ...GAMES[0], libraryId: 7, console: 'nes', path: '/made-up/Test game 1.rom', sortTitle: 'test game 1', overview: 'A made-up game about testing.',
  tagline: '', genres: ['Puzzle'], rating: null, contentRating: '', studio: 'Test studio', runtimeSec: 0, backdrop: '', container: '', videoCodec: '',
  width: 0, height: 0, audioLangs: [], subLangs: [], provider: '', providerId: '', sizeBytes: 2_000_000, addedAt: 1, playMode: '', insertFx: '', titles: {},
  favourite: false, plays: 0, lastPlayed: 0,
}

export const CONSOLE = console_('nes', 'Test console A', 'A', { capabilities: { input: { ports: 2 } } })

const hour = 1_790_000_000
export const save = (slot, more = {}) => ({ slot, updatedAt: hour + slot, size: 1000, hasThumb: false, ...more })
export const SAVES = [save(0), save(1, { name: 'Before the boss' }), save(2), save(100)]

export const CHECK = { ready: true, reason: '', message: '', bios: [], core: { id: 'test_core', name: 'Test core', license: 'GPL-2.0' } }

export const DETAILS = {
  itemId: 301, status: 'done', locked: false, matchSource: 'libretro', matchMethod: 'name', confidence: 90, tags: '', released: '1991-03-04',
  developer: 'Test studio', publisher: 'Test publisher', franchise: 'Test series', players: 2,
  scores: [{ source: 'Test reviews', value: 82, votes: 12, kind: 'critic' }],
  ages: [{ system: 'Test board', value: '12', age: 12 }, { system: 'Other board', value: 'T', age: 13 }],
  art: [], credits: [{ source: 'test', name: 'Test source', site: 'https://example.test', text: '', license: 'CC0' }],
}

export const MINE = { favourite: false, note: '', plays: 3, lastPlayed: hour, cheats: [{ name: 'Lives', enabled: true }], hasBattery: false }

export const GAME_ROUTES = {
  ...everyView('games').routes,
  getGame: ITEM,
  listGameConsoles: [CONSOLE, CONSOLES[1]],
  listGameSaves: SAVES,
  checkGame: CHECK,
  getGameMetadata: DETAILS,
  getGameMeta: MINE,
  listGameEmulators: { emulators: [] },
  listGameVersions: { versions: [] },
  getItemAchievements: { state: 'nokey', game: null, achievements: [] },
  getGameSettings: { resolved: { values: { 'states.resume': 'ask' }, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 },
}

/** The routes of a game's page with some of them replaced. */
export const routes = (more = {}) => ({ ...GAME_ROUTES, ...more })

// A view's frame has no storage, so a choice lasts as long as the view and WittyPlay's first-time tip opens over every page a
// moment after it has drawn. This gives the frame a storage in which the tip has been seen.
const SEEN = `{ const kept = new Map([['wittyplay.ui.wittyplayExitTipSeen', 'true']])
  Object.defineProperty(window, 'localStorage', { configurable: true, value: { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, String(v)), removeItem: (k) => kept.delete(k) } }) }`

/** A scenario's options, for a profile that has seen the first-time tip. */
export const seen = (options) => ({ ...options, init: `${SEEN}\n${options.init ?? ''}` })

/** A scenario that starts once the page is still: its parts arrive one by one and move the buttons, as a press would miss. */
export const scenario = (name, options, body) => anyScenario(name, options, async (page) => {
  await page.settled()
  await body(page)
})
