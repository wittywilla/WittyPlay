// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The made-up answers the administrator's pages need, in the shapes the Rust handlers give (crates/wittyplay/src/api).

// ---- details sources (meta_sources.rs SourceView, worker.rs status) ----

const source = (id, name, more = {}) => ({
  id, name, site: `https://example.org/${id}`, why: `What ${name} is good for.`, gives: ['cover', 'description'], fields: [], cost: 'Free, no account', limit: 'One request a second', sends: 'Game names and console names', credit: `Data from ${name}`, license: 'A made-up licence', on: true, ready: true, saved: [], ...more,
})
const field = (setting, label, hint) => ({ setting, label, ...(hint && { hint }) })

/** The eight sources in their default order. IGDB and RetroAchievements have nothing saved, RAWG has its key. */
export const sources = () => [
  source('igdb', 'IGDB', { fields: [field('igdbClientId', 'Client ID'), field('igdbClientSecret', 'Client secret')], keyUrl: 'https://example.org/keys/igdb', cost: 'Free for non-commercial use', steps: ['Sign in.', 'Register an application.'], ready: false }),
  source('screenscraper', 'ScreenScraper', { fields: [field('ssUser', 'ScreenScraper user name'), field('ssPassword', 'ScreenScraper password'), field('ssDevId', 'Developer id', 'Only if your copy has none'), field('ssDevPassword', 'Developer password', 'Only if your copy has none')], keyUrl: 'https://example.org/keys/ss', cost: 'Free', ready: false, used: 12, allowance: 1000, period: 'day' }),
  source('libretro', 'libretro database'),
  source('libretroart', 'libretro thumbnails'),
  source('wikidata', 'Wikidata and Wikipedia'),
  source('rawg', 'RAWG', { fields: [field('rawgKey', 'API key')], keyUrl: 'https://example.org/keys/rawg', cost: 'Free', saved: ['rawgKey'] }),
  source('tgdb', 'TheGamesDB', { fields: [field('tgdbKey', 'API key')], keyUrl: 'https://example.org/keys/tgdb', cost: 'Free', ready: false }),
  source('retroachievements', 'RetroAchievements', { fields: [field('retroAchievementsKey', 'Web API key')], keyUrl: 'https://example.org/keys/ra', cost: 'Free', gives: ['achievements'], ready: false }),
]

export const metaStatus = (more = {}) => ({
  running: false, phase: '', total: 0, pending: 0, matched: 0, byChecksum: 0, pictures: 0, withPoster: 0, withDetails: 0, consoles: {}, paused: [], keysSet: true, ...more,
})

// ---- files a scan was not sure about (wittyplay-scan GameReview) ----

const suggest = (console, short, name) => ({ console, short, name })
export const A = suggest('nes', 'A', 'Test console A')
export const B = suggest('gb', 'B', 'Test console B')

const line = (id, name, kind, reason, more = {}) => ({ id, path: more.path ?? name, name, size: 2048, kind, reason, suggest: [], ...more })

export const reviewRows = () => [
  line(11, 'maybe one.bin', 'needs', 'Nothing says what console it is for', { path: 'odd/maybe one.bin', suggest: [A] }),
  line(12, 'maybe two.bin', 'needs', 'Nothing says what console it is for', { suggest: [A] }),
  line(13, 'maybe three.bin', 'needs', 'Its name says nothing'),
  line(21, 'locked game.disc', 'blocked', 'It is copy protected', { itemId: 301, suggest: [B] }),
  line(31, 'startup.rom', 'bios', 'A console’s start-up file'),
  line(32, 'twin.nes', 'duplicate', 'The same file as another one', { suggest: [A] }),
  line(33, 'notes.dat', 'other', 'Not a kind of game file', { suggest: [B] }),
  line(41, 'holiday photos.zip', 'ignored', 'You said it is not a game'),
]

/** The list as the route answers it: rows of a kind, the counts by kind. `rows` is kept by the test and changed by apply. */
export function reviewAnswer(rows, kind) {
  const counts = {}
  for (const r of rows) counts[r.kind] = (counts[r.kind] || 0) + 1
  const of = rows.filter((r) => !kind || (kind === 'left' ? !['needs', 'blocked'].includes(r.kind) : r.kind === kind))
  return { items: of, counts, total: of.length }
}

export const importState = (more = {}) => ({
  scanning: false, scan: null, lookup: metaStatus(), review: {}, games: {}, ...more,
})

// ---- a game's page ----

export const GAME = { id: 301, libraryId: 7, kind: 'game', path: '/games/A/Test game 1.nes', title: 'Test game 1', sortTitle: 'test game 1', year: 1990, overview: '', tagline: '', genres: [], rating: null, contentRating: '', studio: '', runtimeSec: 0, poster: 'x', backdrop: '', container: 'nes', videoCodec: '', width: 0, height: 0, audioLangs: [], subLangs: [], provider: '', providerId: '', sizeBytes: 2048, addedAt: 1, updatedAt: 1, console: 'nes', playMode: '', insertFx: '' }

export const gameDetails = (more = {}) => ({ itemId: 301, status: 'done', locked: false, matchSource: 'libretro', matchMethod: 'checksum', confidence: 100, tags: '', released: '', developer: '', publisher: '', franchise: '', players: 1, scores: [], ages: [], art: [], credits: [], detectedBy: 'extension', detectSure: 80, detectWhy: 'The name ends in .nes.', ...more })

// ---- game settings (wittyplay-core settings.rs, api/options.rs) ----

const def = (key, group, label, kind, dflt, more = {}) => ({ key, group, label, kind, default: dflt, ...more })
const choices = (...pairs) => pairs.map(([value, label]) => ({ value, label }))

export const SETTINGS = [
  def('display.aspect', 'display', 'Shape', 'choice', 'original', { section: 'Scaling', choices: choices(['original', 'As the game says'], ['square', 'Square pixels'], ['custom', 'Custom']) }),
  def('display.integer', 'display', 'Whole-number scaling', 'toggle', false, { section: 'Scaling' }),
  def('display.scanlines', 'display', 'Scanlines', 'slider', 0, { section: 'Screen effects', min: 0, max: 1, step: 0.05, shader: true }),
  def('emulation.rewind', 'emulation', 'Rewind', 'toggle', false, { section: 'Rewind' }),
  def('states.resume', 'states', 'When a game starts', 'choice', 'ask', { section: 'Saves', choices: choices(['ask', 'Ask'], ['resume', 'Carry on'], ['fresh', 'Start fresh']) }),
  def('hotkeys.touchBar', 'hotkeys', 'Shortcut buttons on screen', 'toggle', false, { section: 'Touch', help: 'Fast-forward, rewind, quick save and quick load, beside the menu button.' }),
]

export const settingsSchema = () => ({ settings: SETTINGS, presets: [{ name: 'Crisp', description: 'Sharp edges', settings: { 'display.integer': true } }], levels: ['server', 'serverConsole', 'person', 'console', 'game'], maxSlot: 9, undoSlot: 100, prevAutoSlot: 101 })

const LEVELS = ['server', 'serverConsole', 'person', 'console', 'game']

/** The settings routes over one store, as the module resolves them: the highest level that has a value wins. */
export function settingsStore() {
  const layers = new Map() // level + console -> {settings}
  const keyOf = (level, console) => `${level}|${level === 'console' || level === 'serverConsole' ? console : ''}`
  const view = (console = '', item = 0) => {
    const values = {}, sources = {}, seen = {}
    for (const d of SETTINGS) { values[d.key] = d.default; sources[d.key] = 'builtin' }
    for (const level of LEVELS) {
      const l = layers.get(keyOf(level, console))
      if (!l) continue
      seen[level] = l
      for (const [k, v] of Object.entries(l.settings)) { values[k] = v; sources[k] = level }
    }
    return { resolved: { values, sources, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: seen, limits: { maxSpeed: 4, rewindBytes: 33554432, runAhead: true }, console, item }
  }
  return {
    view,
    get: ({ query }) => view(query.console ?? '', Number(query.item ?? 0)),
    put: ({ body }) => {
      const at = keyOf(body.level, body.console ?? '')
      if (body.reset) layers.delete(at)
      else {
        const l = layers.get(at) ?? { settings: {} }
        for (const [k, v] of Object.entries(body.settings ?? {})) if (v === null) delete l.settings[k]; else l.settings[k] = v
        layers.set(at, l)
      }
      return view(body.console ?? '', body.item ?? 0)
    },
  }
}

// ---- controllers (controls.rs, profiles.rs, background.rs) ----

const control = (key, id, label, kind) => ({ key, id, label, kind })
const target = (id, label, group) => ({ id, label, group })
const place = (x, y, size = 0.2) => ({ x, y, size, opacity: 0.55 })

export const background = (more = {}) => ({ version: 0, fit: 'cover', x: 50, y: 50, dim: 50, ...more })

export function controlsData(console = 'nes', more = {}) {
  const touch = { dpad: place(0.15, 0.7, 0.3), a: place(0.88, 0.65), b: place(0.72, 0.75), start: place(0.55, 0.92, 0.12) }
  return {
    console,
    pad: { art: 'dual' },
    controls: [control('dpad', -1, 'D-pad', 'dpad'), control('a', 8, 'A', 'face'), control('b', 0, 'B', 'face'), control('start', 3, 'Start', 'meta')],
    targets: [target(4, 'D-pad up', 'dpad'), target(5, 'D-pad down', 'dpad'), target(8, 'A', 'face'), target(0, 'B', 'face'), target(3, 'Start', 'meta')],
    fromFile: null,
    defaults: {
      gamepad: { 4: { b: 12 }, 5: { b: 13 }, 8: { b: 1 }, 0: { b: 0 }, 3: { b: 9 } },
      keyboard: { 4: 'ArrowUp', 5: 'ArrowDown', 8: 'KeyX', 0: 'KeyZ', 3: 'Enter' },
      remote: {}, options: {},
      touch: { portrait: touch, landscape: touch },
    },
    saved: { keyboard: null, touch: {}, layouts: {} },
    game: 0,
    profiles: [],
    background: background(),
    ...more,
  }
}

/** The controller routes over one store of profiles and one background. */
export function controllerStore(seed = []) {
  let next = 100
  const profiles = seed.map((p) => ({ options: {}, controller: '', active: false, updatedAt: 1, ...p }))
  let bg = background()
  const find = (id) => profiles.findIndex((p) => String(p.id) === String(id))
  const scope = (p) => `${p.kind}|${p.controller}|${p.console ?? ''}|${p.game ?? 0}`
  const claim = (p) => { if (p.active) for (const o of profiles) if (o !== p && scope(o) === scope(p)) o.active = false }
  return {
    get profiles() { return profiles },
    get background() { return bg },
    routes: {
      getConsoleControls: ({ path }) => controlsData(path.console, { background: bg, profiles: profiles.filter((p) => p.active) }),
      putConsoleControls: { ok: true },
      listGameControllers: { layouts: {}, pads: [] },
      listGameProfiles: () => profiles.map((p) => ({ ...p })),
      createGameProfile: ({ body }) => { const p = { ...body, id: next++, updatedAt: 2 }; profiles.unshift(p); claim(p); return { ...p } },
      putGameProfile: ({ path, body }) => { const i = find(path.id); profiles[i] = { ...body, id: profiles[i].id }; claim(profiles[i]); return { ...profiles[i] } },
      deleteGameProfile: ({ path }) => { profiles.splice(find(path.id), 1); return { ok: true } },
      copyGameProfile: ({ path }) => { const p = { ...profiles[find(path.id)], id: next++, active: false }; p.name += ' copy'; profiles.unshift(p); return { ...p } },
      setActiveGameProfile: ({ path, body }) => { const p = profiles[find(path.id)]; p.active = body.active; claim(p); return { ...p } },
      exportGameProfiles: ({ query }) => {
        const want = query.id ? new Set([String(query.id)]) : null // as the module reads it: one value is one id
        return { format: 'wittyplay-controller-profiles', version: 1, profiles: profiles.filter((p) => !want || want.has(String(p.id))).map((p) => ({ ...p, id: 0, active: false, updatedAt: 0 })) }
      },
      importGameProfiles: () => ({ imported: [{ id: next++, name: 'From a file', kind: 'keyboard', controller: 'keyboard', active: false, options: {} }], rejected: [{ index: 1, name: 'Broken one', error: 'no such console' }], notes: ['“Old one” was for a game that isn’t here, so it now applies to the whole console.'] }),
      getGameBackground: () => bg,
      putGameBackground: ({ body }) => { bg = { ...body, version: bg.version }; return bg },
      putGameBackgroundImage: () => { bg = { ...bg, version: 5 }; return bg },
      deleteGameBackground: () => { bg = background(); return bg },
      getGameBackgroundImage: { contentType: 'image/png', base64: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg==' },
    },
  }
}

// ---- setup (setup.rs, performance.rs, library photos.rs) ----

export const performance = (chosen = '') => ({
  chosen, inUse: chosen || 'balanced', recommended: 'balanced', why: '8 processor threads.',
  profiles: [
    { id: 'light', label: 'Light', for: 'Small computers', examples: 'a mini computer', does: 'One game at a time.', settings: {} },
    { id: 'balanced', label: 'Balanced', for: 'Six cores', examples: 'a mid-range computer', does: 'Two games at once.', settings: {} },
  ],
})
export const consolePhotos = (enabled = false) => ({ enabled, cutout: false, notice: 'Photos come from a public library, each under its own licence.', wikidata: true })

// ---- what a person has chosen, on this device ----

/**
 * A script run before a view's own that gives it a localStorage holding the person's choices (the sandboxed frame of a view has
 * none, so the view otherwise keeps them only while it is open).
 */
export const deviceChoices = (choices = {}) => `(() => {
  // Someone who has choices has been here before: the first-time tip is not due.
  const kept = new Map(Object.entries(${JSON.stringify({ wittyplayExitTipSeen: true, ...choices })}).map(([k, v]) => ['wittyplay.ui.' + k, JSON.stringify(v)]))
  Object.defineProperty(window, 'localStorage', { configurable: true, value: { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => { kept.set(k, String(v)) }, removeItem: (k) => { kept.delete(k) } } })
})()`

// ---- game pictures and brand logos (library/pictures.rs, library/logos.rs) ----

export const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg=='
export const WARNING = ['Made-up warning one.', 'Made-up warning two.']

/** The server's choices and brand logos, kept as the module keeps them. */
export function pictureStore({ server = {}, games = {}, logos = false } = {}) {
  let s = server
  let g = { ...games }
  let enabled = logos
  const logoList = () => (enabled ? { nes: { id: 9, version: 2, opaque: false, name: 'Test console A', source: 'commons', sourceUrl: 'https://example.org/logo-page', license: 'A free licence', licenseUrl: 'https://example.org/licence', credit: 'A. Drawer' } } : {})
  const state = () => ({ enabled, logos: logoList(), warning: WARNING })
  return {
    routes: {
      getGamePictures: () => ({ server: s, games: g, caseStyles: ['cart-nes'] }),
      putGamePictures: ({ body }) => { s = { default: body.default, consoles: body.consoles }; return { server: s, applied: (body.games ?? []).length ? 1 : 0, unmatched: Math.max(0, (body.games ?? []).length - 1) } },
      putGamePicture: ({ path, body }) => { if (Object.keys(body).length) g[path.id] = body; else delete g[path.id]; return body },
      downloadGamePictures: () => ({ wittyplay: 1, name: 'This server', ...s }),
      checkGamePictures: ({ body }) => ({ doc: body, matches: (body.games ?? []).map((x) => (x.match.title === 'Test game 1' ? [301] : [])), partial: false }),
      getBrandLogos: state,
      putBrandLogos: ({ body }) => { enabled = body.enabled; return state() },
      deleteBrandLogos: () => { enabled = false; return { removed: 3, enabled: false } },
      getBrandLogoImage: { contentType: 'image/png', base64: PNG },
    },
  }
}
