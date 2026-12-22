// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Made-up games, consoles and answers for the library, console and Games pages, in the shapes the Rust
// handlers answer (api/listing.rs, api/home.rs, api/consoles.rs, api/library/details.rs, gameindex_shape.rs).
import { problem } from '../driver.mjs'
import { console_ } from './common.mjs'

const now = Math.floor(Date.now() / 1000)

/** One game as GET /games and the home answer it (gameindex_shape::shape, then gameindex::card). */
export const game = (id, title, con, more = {}) => ({
  id, libraryId: 7, kind: 'game', path: `/g/${id}.rom`, title, sortTitle: title.toLowerCase(), year: 1990, overview: '', tagline: '', genres: [], rating: null, contentRating: '',
  studio: '', runtimeSec: 0, poster: `/api/v2/pictures/${id}`, backdrop: '', container: '', videoCodec: '', width: 0, height: 0, audioLangs: [], subLangs: [], provider: '', providerId: '',
  sizeBytes: 10, addedAt: 1000 + id, updatedAt: 1000 + id, playMode: '', insertFx: '', console: con, titles: {}, favourite: false, plays: 0, lastPlayed: 0, ...more,
})

// Ratings, years and additions all differ from the alphabet, so each sort draws its own order.
export const GAMES = [
  game(301, 'Test game Apple', 'nes', { year: 1987, rating: 6.0, genres: ['Puzzle'], addedAt: 500, favourite: true, plays: 2, lastPlayed: now - 7200 }),
  game(302, 'Test game Birch', 'nes', { year: 1993, rating: 9.0, genres: ['Racing'], addedAt: 400, plays: 9, lastPlayed: now - 90000 }),
  game(303, 'Test game Cedar', 'gb', { year: 1998, rating: 7.5, genres: ['Racing'], addedAt: 600 }),
  game(304, 'Test game Dune', 'gb', { year: 2001, rating: 8.0, genres: ['Puzzle'], addedAt: 300 }),
  game(305, 'Test game Elm', 'snes', { year: 1995, rating: 5.0, genres: ['Racing'], addedAt: 700, favourite: true, plays: 1, lastPlayed: now - 600 }),
  game(306, 'Test game Fern', 'ps1', { year: 1999, rating: 4.0, genres: ['Racing'], addedAt: 800 }),
]

const shelf = (kind, aspect, height) => ({ kind, aspect, height })
export const CONSOLES = [
  console_('nes', 'Test console A', 'A', { count: 2, totalGames: 2, library: 7, era: '8-bit', launched: 1983, ended: 1995, media: 'cart', ready: true, installed: [{ id: 'corea', name: 'Test core A', license: 'GPL' }], playsOn: 'corea', cores: [{ id: 'corea', name: 'Test core A', license: 'GPL' }], capabilities: { input: { ports: 2 } }, shelf: { case: shelf('box', 0.71, 1), cart: shelf('cart', 0.89, 1) } }),
  console_('gb', 'Test console B', 'B', { count: 2, totalGames: 2, library: 7, era: 'pocket', launched: 1989, media: 'pocket', software: true, shelf: { case: shelf('box', 0.96, 0.6), cart: shelf('cart', 0.88, 0.5) } }),
  console_('snes', 'Test console C', 'C', { count: 1, totalGames: 1, library: 7, era: '16-bit', media: 'cart', ready: false, reason: 'core', message: 'Needs a core installed.', shelf: { case: shelf('box', 1.39, 0.68), cart: shelf('cart', 1.18, 0.82) } }),
  console_('ps1', 'Test console D', 'D', { count: 1, totalGames: 1, library: 7, era: 'disc', media: 'disc', ready: false, reason: 'gpu', message: 'This server has no graphics card for these games.' }),
  console_('md', 'Test console E', 'E', { count: 0, totalGames: 0, era: '16-bit', media: 'cart' }),
  console_('gg', 'Test console F', 'F', { count: 0, totalGames: 0, ready: false, reason: 'core' }),
]

export const LIBRARIES = [{ id: 7, name: 'Test games', type: 'games', paths: [], createdAt: 0, lastScanAt: null, scanning: false, itemCount: 6 }]

const rank = {
  title: (a, b) => a.sortTitle.localeCompare(b.sortTitle),
  released: (a, b) => b.year - a.year,
  rating: (a, b) => (b.rating ?? -1) - (a.rating ?? -1),
  added: (a, b) => b.addedAt - a.addedAt,
  played: (a, b) => b.plays - a.plays || b.lastPlayed - a.lastPlayed,
  favourites: (a, b) => Number(b.favourite) - Number(a.favourite) || b.lastPlayed - a.lastPlayed,
}

/** GET /games over `games`, filtering, sorting and paging as api/listing.rs does. */
export const listGames = (games = GAMES) => ({ query: q }) => {
  let out = games.filter((g) => (!q.console || g.console === q.console)
    && (!q.q || String(q.q).toLowerCase().split(/\s+/).every((w) => g.title.toLowerCase().includes(w)))
    && (!q.genre || g.genres.some((x) => x.toLowerCase() === String(q.genre).toLowerCase()))
    && (!q.decade || Math.floor(g.year / 10) * 10 === Number(q.decade))
    && (!q.players || Number(q.players) <= 2)
    && (!q.minRating || (g.rating ?? 0) >= Number(q.minRating)))
  const by = rank[q.sort || 'title']
  out = out.sort((a, b) => by(a, b) || rank.title(a, b))
  // As the module does it today: only the year has a direction to turn (desc=0), the rest keep theirs.
  if (q.sort === 'released' && String(q.desc) === '0') out.reverse()
  const limit = Number(q.limit) || 50, offset = Number(q.offset) || 0
  return { items: out.slice(offset, offset + limit), total: out.length, offset, limit }
}

export const home = (more = {}) => ({
  hero: [GAMES[0], GAMES[1], GAMES[2]],
  continue: [],
  recent: [GAMES[5], GAMES[4]],
  favourites: [GAMES[0], GAMES[4]],
  favouriteIds: [301, 305],
  mostPlayed: [GAMES[1]],
  shelves: [{ kind: 'genre', name: 'Racing', count: 4, items: [GAMES[1], GAMES[2], GAMES[4], GAMES[5]] }, { kind: 'series', name: 'Test saga', count: 2, items: [GAMES[0], GAMES[1]] }],
  ...more,
})

export const facets = {
  genres: [{ value: 'Racing', count: 4 }, { value: 'Puzzle', count: 2 }],
  decades: [{ value: '1980', count: 1 }, { value: '1990', count: 4 }, { value: '2000', count: 1 }],
  players: [{ value: '1', count: 3 }, { value: '2', count: 3 }],
  rated: 6,
  series: [{ value: 'Test saga', count: 2 }],
  letters: [{ value: 'T', count: 6 }],
}

const idle = { running: false, phase: '', total: 0, pending: 0, matched: 0, byChecksum: 0, pictures: 0, withPoster: 0, withDetails: 0, consoles: {}, paused: [], keysSet: true }

/** What every page here asks for, with the answers of a server that has the games above and nothing going on. */
export const routes = (more = {}) => ({
  listGameLibraries: LIBRARIES,
  listGameConsoles: CONSOLES,
  listGames: listGames(),
  getGamesHome: home(),
  listGameFacets: facets,
  getGamesScanning: { scanning: [] },
  getGamesLibraryScan: { scanning: false },
  listGamesPlaying: {},
  listOnlineInvites: { received: [] },
  listGameControllers: { layouts: {}, pads: [] },
  getGamePictures: {},
  getBrandLogos: { enabled: false, logos: {}, warning: [] },
  getGameMetaStatus: idle,
  getGamesImport: { scanning: false, scan: null, lookup: idle, review: {}, games: {} },
  reviewGamesLibrary: { items: [], counts: {}, total: 0 },
  getLibraryRefresh: { running: false, done: 0, total: 0 },
  getConsolePhoto: problem(404, 'WM404', 'no picture of this console'),
  // The details panel beside the games asks for the chosen game, what is known of it and its achievements.
  getGame: ({ path }) => GAMES.find((g) => String(g.id) === String(path.id)) || GAMES[0],
  getGameMetadata: ({ path }) => ({ itemId: Number(path.id), status: 'done', locked: false, matchSource: '', matchMethod: '', confidence: 0, tags: '', released: '', developer: '', publisher: '', franchise: '', players: 1, scores: [], ages: [], art: [], credits: [] }),
  getItemAchievements: { state: 'nokey' },
  ...more,
})

/** Closes the first-visit tip, as a person does, on the pages in WittyPlay's frame (it opens a moment after the page). */
export async function closeTip(page) {
  await page.click('button', /Continue$/)
  await page.click('button', /Got it$/)
  await page.none('dialog')
}

/** Chooses a game beside the games, and waits for the panel to have what it asks about it: its buttons move until then. */
export async function chooseGame(page, name) {
  await page.click('link', name)
  await page.called('getItemAchievements')
  await page.settled()
}

/** The titles of the game links or buttons inside a part of the page, in order. */
export const titlesIn = async (page, role, within) => (await page.all(role, /Test game/, { within })).map((e) => /Test game \w+/.exec(e.name)[0])

/** Waits until the games inside a part of the page are these, in this order. */
export async function drawn(page, role, within, titles) {
  let have = []
  await page.until(`${within[1]} to show ${titles.join(', ')}`, async () => (have = await titlesIn(page, role, within)).join() === titles.join())
    .catch((e) => { e.message += `\nit shows: ${have.join(', ')}`; throw e })
}

/** What a game's own page asks for, when a test opens one. (The saves are answered as unavailable: api.json says an object where the module answers a list.) */
export const gamePage = {
  listGameEmulators: { emulators: [] }, listGameSaves: problem(503, 'WM503', 'not now'), listGameVersions: { versions: [] }, checkGame: { ready: true, bios: [] },
  getGameMeta: { favourite: false, note: '', rating: 0, plays: 0, lastPlayed: 0, playSeconds: 0 },
}
