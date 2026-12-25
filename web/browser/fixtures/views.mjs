// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What each view needs to open (views.test.mjs).
import { readFileSync } from 'node:fs'
import { CONSOLES, GAMES, LIBRARIES } from './common.mjs'

const EFFECTS = JSON.parse(readFileSync(new URL('../../../crates/wittyplay-core/data/effects.json', import.meta.url), 'utf8'))

const routes = {
  listGameLibraries: LIBRARIES,
  listGameConsoles: CONSOLES,
  listGames: { items: GAMES, total: GAMES.length },
  getGame: GAMES[0],
  getGamesHome: { hero: GAMES.slice(0, 1), continue: [], recent: GAMES, favourites: [], mostPlayed: [], shelves: [] },
  getPcGames: { games: [], pcs: 0 },
  listGamesPlaying: {},
  listOnlineInvites: { invites: [] },
  listGameProfiles: [],
  getGameMetaStatus: { running: false, phase: '', total: 0, pending: 0, matched: 0, byChecksum: 0, pictures: 0, withPoster: 0, withDetails: 0, consoles: {}, paused: [], keysSet: true },
  getGameMetaSources: { sources: [] },
  listGameControllers: { layouts: {}, pads: [] },
  getConsoleControls: { console: 'nes', pad: { face: [], meta: [], art: 'dual' }, controls: [], targets: [], defaults: { gamepad: {}, keyboard: {}, remote: {}, touch: { portrait: {}, landscape: {} }, options: {} }, saved: { keyboard: null, touch: {}, layouts: {} }, game: 0, profiles: [], background: {} },
  getGameSettings: { resolved: { values: {}, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 },
  getGameSettingsSchema: { settings: [], categories: [], presets: [], levels: [], effects: EFFECTS },
  prepareGame: { state: 'ready', done: 1, total: 1 },
  getGamePictures: {},
  getCustomCores: { enabled: false, canEnable: true, sandbox: '', haveRunner: true, platform: 'linux/amd64', libraryExt: '.so', maxUploadMB: 256, coresDir: '/cores', systemDir: '/bios', cores: [], consoles: [], placed: [], audit: [], padChoices: [], otherCores: [] },
}

const params = { mapping: { item: 'nes' }, 'custom-cores': { of: 'on' } }

export const everyView = (view) => ({ view, params: params[view] ?? {}, routes })
