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

// ---- controllers ----

const control = (key, id, label, kind) => ({ key, id, label, kind })
const target = (id, label, group) => ({ id, label, group })
const place = (x, y, size = 0.2) => ({ x, y, size, opacity: 0.55 })

export const background = (more = {}) => ({ version: 0, fit: 'cover', x: 50, y: 50, dim: 50, ...more })

export function controlsData(console = 'nes', more = {}) {
  const touch = { dpad: place(0.15, 0.7, 0.3), a: place(0.88, 0.65), b: place(0.72, 0.75), start: place(0.55, 0.92, 0.12) }
  return {
    console,
    pad: { art: 'dual', face: [{ id: 8, label: 'A' }, { id: 0, label: 'B' }], meta: [{ id: 3, label: 'Start' }] },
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
