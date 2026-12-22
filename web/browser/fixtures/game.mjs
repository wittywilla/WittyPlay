// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// One made-up game as the player opens it: what each route the view calls answers, in the shape the module's handlers give
// (crates/wittyplay/src/api). Nothing here names a real game, console or company.
import { CONSOLES, GAMES, console_ } from './common.mjs'
import { everyView } from './views.mjs'

const ITEM = {
  ...GAMES[0], libraryId: 7, console: 'nes', path: '/made-up/Test game 1.rom', sortTitle: 'test game 1', overview: 'A made-up game about testing.',
  tagline: '', genres: ['Puzzle'], rating: null, contentRating: '', studio: 'Test studio', runtimeSec: 0, backdrop: '', container: '', videoCodec: '',
  width: 0, height: 0, audioLangs: [], subLangs: [], provider: '', providerId: '', sizeBytes: 2_000_000, addedAt: 1, playMode: '', insertFx: '', titles: {},
  favourite: false, plays: 0, lastPlayed: 0,
}

const GAME_ROUTES = {
  ...everyView('player').routes,
  getGame: ITEM,
  listGameConsoles: [console_('nes', 'Test console A', 'A', { capabilities: { input: { ports: 2 } } }), CONSOLES[1]],
  listGameSaves: [],
  getGameSettings: { resolved: { values: { 'states.resume': 'ask' }, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 },
}

/** The routes of a game with some of them replaced. */
export const routes = (more = {}) => ({ ...GAME_ROUTES, ...more })
