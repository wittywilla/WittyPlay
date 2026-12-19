// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The games the pages list and open: listGames (GET /games), getGame (GET /games/{id}) and listGameLibraries (GET /libraries) are
// operations of api.json now, and the views ask for them with the parameters api.json documents, not the server's old /items.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { api, PENDING, resolve } from '../app/api'
import { useHost } from '../app/bridge'
import { ROUTE_SORTS } from '../app/pages/games/sorts'

const here = new URL('../app/', import.meta.url)
const read = (rel: string) => readFileSync(new URL(rel, here), 'utf8')
const apiJson = JSON.parse(readFileSync(new URL('../../api.json', import.meta.url), 'utf8'))
const walk = (dir: URL): string[] => readdirSync(dir).flatMap((n) => {
  const u = new URL(n + (statSync(new URL(n, dir)).isDirectory() ? '/' : ''), dir)
  return u.pathname.endsWith('/') ? walk(u) : [fileURLToPath(u)]
})
const sources = walk(here).filter((p) => /\.tsx?$/.test(p) && !/[\\/]operations\.ts$/.test(p))

const listParams: { name: string; description?: string }[] = apiJson.paths['/games'].get.parameters
const documented = new Set(listParams.map((p) => p.name))
// api.json can't carry an enum on a parameter (witty check, WM3010), so the sorts are one list in the web code, held to
// both the route's description and the Rust enum the server parses the sort with.
const sorts: string[] = [...ROUTE_SORTS]

test('the sorts the web code lists are the ones the route documents and the server parses', () => {
  const description = listParams.find((p) => p.name === 'sort')!.description ?? ''
  for (const s of sorts) assert.ok(description.includes(s), `api.json's sort description lacks ${s}`)
  const rust = readFileSync(new URL('../../crates/wittyplay/src/api/listing.rs', import.meta.url), 'utf8')
  const arms = rust.slice(rust.indexOf('fn of(s: &str)'), rust.indexOf('_ => return Err'))
  const parsed = [...arms.matchAll(/"([a-z]+)"(?= *(?:=>|\|))/g)].map((m) => m[1])
  assert.deepEqual([...new Set(parsed)].sort(), [...sorts].sort(), 'the Sort enum of listing.rs')
})

test('the games list, a game and the libraries are routes of api.json, no longer pending', () => {
  assert.equal(resolve('GET', '/games?library=1&sort=title')?.op, 'listGames')
  assert.equal(resolve('GET', '/modules/wittyplay/games/12')?.op, 'getGame')
  assert.deepEqual(resolve('GET', '/games/12')?.path, { id: '12' })
  assert.equal(resolve('GET', '/libraries')?.op, 'listGameLibraries')
  // A literal route still beats the game's id.
  assert.equal(resolve('GET', '/games/home?library=1')?.op, 'getGamesHome')
  assert.equal(resolve('GET', '/games/facets?library=1')?.op, 'listGameFacets')
  const pending = PENDING.map((p) => p[2])
  for (const op of ['listGames', 'getGame', 'listGameLibraries']) assert.ok(!pending.includes(op), `${op} is still PENDING`)
  assert.equal(apiJson.paths['/games'].get.operationId, 'listGames')
  assert.equal(apiJson.paths['/games/{id}'].get.operationId, 'getGame')
  assert.equal(apiJson.paths['/libraries'].get.operationId, 'listGameLibraries')
})

test('the calls go to the host as the operations with their path and query', async () => {
  const calls: { op: string; o: unknown }[] = []
  useHost({ call: async (op: string, o: unknown) => { calls.push({ op, o }); return { items: [], total: 0 } } })
  await api.get('/games?library=3&console=snes&sort=rating&limit=24&offset=48&q=star%20tide')
  await api.get('/games/12')
  await api.get('/libraries')
  assert.deepEqual(calls[0], { op: 'listGames', o: { path: {}, query: { library: '3', console: 'snes', sort: 'rating', limit: '24', offset: '48', q: 'star tide' } } })
  assert.deepEqual(calls[1], { op: 'getGame', o: { path: { id: '12' } } })
  assert.deepEqual(calls[2], { op: 'listGameLibraries', o: { path: {} } })
})

test('the views list games with the parameters and sorts api.json documents', () => {
  // Every query the views build that has a library in it: the name of each parameter and a sort written out.
  let seen = 0
  for (const p of sources) {
    const text = readFileSync(p, 'utf8')
    for (const m of text.matchAll(/`(?:\/games\?)?(library=\$\{[^`]*)`/g)) {
      seen++
      for (const part of m[1].split('&')) {
        const name = part.split('=')[0]
        assert.ok(documented.has(name), `${p}: ${name} is no parameter of listGames (${m[1]})`)
        const sort = /^sort=([a-z]+)$/.exec(part)
        if (sort) assert.ok(sorts.includes(sort[1]), `${p}: sort ${sort[1]} is none of ${sorts}`)
      }
    }
  }
  assert.ok(seen >= 8, `only ${seen} game queries found: the scan lost its way`)
  // The sorts the library page offers are all sorts of the route.
  const page = read('pages/games/Library.tsx')
  const sortsFile = read('pages/games/sorts.ts')
  const offered = [...sortsFile.matchAll(/(?:ways|one)\('([a-z]+)'/g)].map((m) => m[1])
  assert.ok(offered.length >= 5, 'the sorts the page offers')
  for (const s of offered) assert.ok(sorts.includes(s), `the page offers sort ${s}`)
})

test('no view asks for the server’s old item routes of a game any more', () => {
  for (const p of sources) {
    if (/[\\/]api\.ts$/.test(p)) continue
    const lines = readFileSync(p, 'utf8').split('\n')
    lines.forEach((l, i) => {
      if (l.trim().startsWith('//')) return
      // A game's edit and artwork are still PENDING routes (PUT /items/{id}); reading one or listing them is not.
      const reads = /api\.get(?:<[^(]*>)?\(\s*`\/items[/?]/.test(l) && !/artwork/.test(l)
      assert.ok(!reads, `${p}:${i + 1} reads /items: ${l.trim()}`)
      assert.ok(!/(?:kind=game|[&?]search=)/.test(l), `${p}:${i + 1} sends a parameter listGames does not have: ${l.trim()}`)
    })
  }
})

test('the library page offers every sort of the route, Most played and Favourites among them', async () => {
  const { SORTS, MORE_SORTS, DEFAULT_SORT } = await import('../app/pages/games/sorts')
  const { gameFiltersSpec } = await import('../app/pages/games/specs/gameLibrary')
  const all = [...SORTS, ...MORE_SORTS]
  assert.equal(all.find((s) => s.id === 'played')?.label, 'Most played')
  assert.equal(all.find((s) => s.id === 'favourites')?.label, 'Favourites')
  // Every sort the route has is offered, and the one that is chosen by default is one of them.
  assert.deepEqual([...new Set(all.map((s) => s.id))].sort(), [...sorts].sort())
  assert.ok(sorts.includes(DEFAULT_SORT))
  // Latest first and earliest first are both on the page, on the same sort.
  const chips = SORTS.map((s) => s.label)
  assert.ok(chips.includes('Newest first') && chips.includes('Oldest first'))
  const released = SORTS.filter((s) => s.id === 'released')
  assert.deepEqual(released.map((s) => s.desc), ['', '0'])
  // The sheet lists them all, and the chosen one is on.
  const sheet = JSON.stringify(gameFiltersSpec('favourites', [...all], [], {}))
  // Every way round of a sort that has one is its own option, and the key is unique.
  assert.equal(new Set(all.map((s) => s.key)).size, all.length)
  for (const s of all) assert.ok(sheet.includes(`"sort:${s.key}"`) && sheet.includes(s.label), `${s.id} is not in the sheet`)
  // The page uses them and doesn't keep a list of its own.
  const page = read('pages/games/Library.tsx')
  assert.ok(/from '\.\/sorts'/.test(page) && !/const SORTS = \[/.test(page))
  assert.ok(/MORE_SORTS\.some\(/.test(page), 'a sort chosen in the sheet is shown on the page')
})

test('the home answer draws every game as listGames does: a number for its id, and this person’s marks', async () => {
  const game = { id: 7, libraryId: 1, kind: 'game', title: 'A', favourite: true, plays: 3, lastPlayed: 100 }
  const home = { hero: [game], continue: [{ item: game, plays: 3, lastPlayed: 100 }], recent: [game], favourites: [game], favouriteIds: [7], mostPlayed: [game], shelves: [{ kind: 'genre', name: 'G', count: 1, items: [game] }] }
  useHost({ call: async (op: string) => (op === 'getGamesHome' ? home : { items: [game], total: 1 }) })
  const h = await api.get<typeof home>('/games/home?library=1')
  assert.equal(typeof h.recent[0].id, 'number')
  assert.deepEqual(h.favouriteIds, h.favourites.map((g) => g.id))
  assert.deepEqual([h.mostPlayed[0].favourite, h.mostPlayed[0].plays, h.continue[0].item.lastPlayed], [true, 3, 100])
  assert.equal(h.shelves[0].items[0].id, 7)
  // The views read the marks from the shape the type names.
  const data = read('pages/games/data.ts')
  assert.ok(/export type Game = Item & \{ favourite: boolean; plays: number; lastPlayed: number \}/.test(data))
  assert.ok(/hero: Game\[\]/.test(data) && /mostPlayed: Game\[\]/.test(data) && /item: Game;/.test(data))
})

test('a sort with a direction sends the sort and desc the route documents, and the page keeps both in its address', async () => {
  const { SORTS, MORE_SORTS, sortOptionOf } = await import('../app/pages/games/sorts')
  const desc = new Set(listParams.map((p) => p.name))
  assert.ok(desc.has('desc'))
  // The route goes greatest and latest first, A to Z the other way: each reverse sends the other value of desc.
  const way = (id: string) => [...SORTS, ...MORE_SORTS].filter((s) => s.id === id).map((s) => s.desc)
  for (const id of ['rating', 'released', 'added']) assert.deepEqual(way(id), ['', '0'], id)
  assert.deepEqual(way('title'), ['', '1'])
  assert.deepEqual(way('played'), [''])
  assert.deepEqual(way('favourites'), [''])
  // What an address says picks the option back: sort=released&desc=0 is Oldest first, and a desc that means nothing is the default.
  assert.equal(sortOptionOf('released', '0').label, 'Oldest first')
  assert.equal(sortOptionOf('released', '').label, 'Newest first')
  assert.equal(sortOptionOf('released', 'x').label, 'Newest first')
  assert.equal(sortOptionOf('title', '1').label, 'Z to A')
  assert.equal(sortOptionOf('', '').key, 'rating')
  assert.equal(sortOptionOf('played', '0').key, 'played')
  // The page puts the chosen desc in the query it sends.
  assert.ok(/sort=\$\{sort\}\$\{desc \? '&desc=' \+ desc : ''\}/.test(read('pages/games/Library.tsx')))
  // And the route takes it through to the host.
  const calls: { op: string; o: any }[] = []
  useHost({ call: async (op: string, o: unknown) => { calls.push({ op, o: o as any }); return { items: [], total: 0 } } })
  await api.get('/games?library=1&sort=released&desc=0')
  assert.deepEqual(calls[0].o.query, { library: '1', sort: 'released', desc: '0' })
})
