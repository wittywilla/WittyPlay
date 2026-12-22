// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What each view needs to open (views.test.mjs).
import { CONSOLES, GAMES, LIBRARIES } from './common.mjs'

const idle = { running: false, pending: 0, pictures: 0, total: 0 }

const routes = {
  listGameLibraries: LIBRARIES,
  listGameConsoles: CONSOLES,
  listGames: { items: GAMES, total: GAMES.length },
  getGame: GAMES[0],
  getGamesScanning: { scanning: false },
  getGamesLibraryScan: { scanning: false },
  getGamesHome: { hero: [], shelves: [], continue: [], recent: GAMES.slice(0, 4), favourites: GAMES.slice(4), favouriteIds: [305, 306], mostPlayed: [] },
  listGamesPlaying: {},
  listRecentGames: [],
  listOnlineInvites: { invites: [] },
  listGameProfiles: [],
  getGamesImport: { scanning: false, review: {}, lookup: idle },
  getLibraryRefresh: idle,
  reviewGamesLibrary: { scanning: false, lookup: idle, items: [], counts: {}, total: 0 },
  getGameMetaStatus: { running: false, phase: '', total: 0, pending: 0, matched: 0, byChecksum: 0, pictures: 0, withPoster: 0, withDetails: 0, consoles: {}, paused: [], keysSet: true },
  getGameMetaSources: { sources: [] },
  listPerformanceProfiles: { profiles: [{ id: 'balanced', label: 'Balanced', text: '' }], inUse: 'balanced', chosen: '', recommended: 'balanced' },
  listGameControllers: { layouts: {}, pads: [] },
  getConsoleControls: { console: 'nes', pad: { buttons: [] }, controls: [], targets: [], defaults: { gamepad: {}, keyboard: {}, remote: {}, touch: { portrait: { items: [] }, landscape: { items: [] } }, options: {} }, saved: { keyboard: null, touch: {} }, game: 0, profiles: [], background: {} },
  getGameSettings: { resolved: { values: {}, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 },
  getGameSettingsSchema: { settings: [], categories: [], presets: [], levels: [] },
  prepareGame: { state: 'ready', done: 1, total: 1 },
  getGaming: {},
  getGamingSettings: {},
  listCoreFixes: { fixes: [] },
  getConsolePhotos: { enabled: false },
  getGamePictures: {},
  getBrandLogos: {},
  listGameFacets: {},
}

const params = { games: { library: '7' }, player: { item: '301' }, store: { section: 'games-support' } }

export const everyView = (view) => ({ view, params: params[view] ?? {}, routes })
