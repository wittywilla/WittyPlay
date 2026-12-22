// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The games the pages list and open: listGames (GET /games), getGame (GET /games/{id}) and listGameLibraries (GET /libraries) are
// operations of api.json now, and the views ask for them with the parameters api.json documents, not the server's old /items.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { api, resolve } from '../app/api'
import { useHost } from '../app/bridge'

const here = new URL('../app/', import.meta.url)
const apiJson = JSON.parse(readFileSync(new URL('../../api.json', import.meta.url), 'utf8'))
const walk = (dir: URL): string[] => readdirSync(dir).flatMap((n) => {
  const u = new URL(n + (statSync(new URL(n, dir)).isDirectory() ? '/' : ''), dir)
  return u.pathname.endsWith('/') ? walk(u) : [fileURLToPath(u)]
})
const sources = walk(here).filter((p) => /\.tsx?$/.test(p) && !/[\\/]operations\.ts$/.test(p))

const listParams: { name: string; description?: string }[] = apiJson.paths['/games'].get.parameters

test('the sorts the server parses are the ones the route documents', () => {
  const description = listParams.find((p) => p.name === 'sort')!.description ?? ''
  const rust = readFileSync(new URL('../../crates/wittyplay/src/api/listing.rs', import.meta.url), 'utf8')
  const arms = rust.slice(rust.indexOf('fn of(s: &str)'), rust.indexOf('_ => return Err'))
  const parsed = [...arms.matchAll(/"([a-z]+)"(?= *(?:=>|\|))/g)].map((m) => m[1])
  assert.ok(parsed.length > 0)
  for (const s of parsed) assert.ok(description.includes(s), `api.json's sort description lacks ${s}`)
})

test('the games list, a game and the libraries are routes of api.json', () => {
  assert.equal(resolve('GET', '/games?library=1&sort=title')?.op, 'listGames')
  assert.equal(resolve('GET', '/modules/wittyplay/games/12')?.op, 'getGame')
  assert.deepEqual(resolve('GET', '/games/12')?.path, { id: '12' })
  assert.equal(resolve('GET', '/libraries')?.op, 'listGameLibraries')
  // A literal route still beats the game's id.
  assert.equal(resolve('GET', '/games/home?library=1')?.op, 'getGamesHome')
  assert.equal(resolve('GET', '/games/facets?library=1')?.op, 'listGameFacets')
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

test('no view asks for the server’s old item routes of a game any more', () => {
  for (const p of sources) {
    if (/[\\/]api\.ts$/.test(p)) continue
    const lines = readFileSync(p, 'utf8').split('\n')
    lines.forEach((l, i) => {
      if (l.trim().startsWith('//')) return
      // A game's edit and artwork are the module's own routes (PUT /items/{id}, its artwork); reading or listing items is not.
      const reads = /api\.get(?:<[^(]*>)?\(\s*`\/items[/?]/.test(l) && !/artwork/.test(l)
      assert.ok(!reads, `${p}:${i + 1} reads /items: ${l.trim()}`)
      assert.ok(!/(?:kind=game|[&?]search=)/.test(l), `${p}:${i + 1} sends a parameter listGames does not have: ${l.trim()}`)
    })
  }
})

