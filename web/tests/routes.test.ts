// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The player's calls to the module and what a frame can do with a file. Every route the player's files write down (by method
// and path, as the old pages called them) must be a route of api.json or one of the PENDING ones api.ts names, or the
// call would fail in the view with "is not a route this module has".
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from '../app/api'
import { useHost } from '../app/bridge'
import { downloadBlob } from '../settings'
import { load, save } from '../input'

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const FILES = ['../Player.tsx', '../Panels.tsx', '../Osd.tsx', '../settings.ts', '../saves.ts', '../app/pages/Games.tsx', '../app/pages/games/emulatorsApi.ts', '../app/pages/games/EmulatorPlay.tsx', '../app/pages/games/CorePicker.tsx', '../app/pages/games/scanning.ts', '../app/pages/games/consoles.tsx']

// The method a call names, with the path after it: api.get('/x'), api.post(`/x`), host.request('PUT', '/x'), host.upload('POST', `/x`).
function calls(raw: string): { method: string; path: string; where: string }[] {
  const src = raw.replace(/\$\{[^{}`]*\}/g, (m) => (m === '${M}' ? m : '1'))
  const constant = /const M = '([^']+)'/.exec(src)?.[1] ?? ''
  const out: { method: string; path: string; where: string }[] = []
  const verb: Record<string, string> = { get: 'GET', post: 'POST', put: 'PUT', patch: 'PATCH', del: 'DELETE' }
  const clean = (p: string) => p.replaceAll('${M}', constant).replace(/\$\{[^}]*$/, '').replace(/\$\{[^}]*\}/g, '1')
  for (const m of src.matchAll(/\bapi\.(get|post|put|patch|del)(?:<[^>(]*(?:<[^>]*>)?[^>(]*>)?\(\s*[`'"]([^`'"]+)[`'"]/g)) out.push({ method: verb[m[1]], path: clean(m[2]), where: m[0] })
  for (const m of src.matchAll(/\b(?:request|upload)(?:<[^(]*>)?\(\s*'(GET|POST|PUT|PATCH|DELETE)',\s*[`'"]([^`'"]+)[`'"]/g)) out.push({ method: m[1], path: clean(m[2]), where: m[0] })
  for (const m of src.matchAll(/\bupload(?:<[^(]*>)?\(\s*'(GET|POST|PUT|PATCH|DELETE)',\s*[`'"]([^`'"]+)[`'"]/g)) out.push({ method: m[1], path: clean(m[2]), where: m[0] })
  return out
}

test('every route the player writes down is a route of the module', () => {
  let seen = 0
  for (const f of FILES) {
    for (const c of calls(read(f))) {
      seen++
      assert.ok(resolve(c.method, c.path), `${f}: ${c.method} ${c.path} is no route`)
    }
  }
  assert.ok(seen > 30, `only ${seen} calls found: the scan lost its way`)
})

test('the stream and the desktop are sockets, and the pictures are routes of bytes', () => {
  assert.equal(resolve('GET', '/modules/wittyplay/play/abc/stream')?.op, 'openPlayStreamSocket')
  assert.equal(resolve('GET', '/modules/wittyplay/game-bezels/4')?.op, 'getGameBezel')
  assert.equal(resolve('GET', '/modules/wittyplay/games/3/saves/2/thumb')?.op, 'getGameSaveThumb')
  assert.equal(resolve('PUT', '/modules/wittyplay/game-background/image')?.op, 'putGameBackgroundImage')
  assert.equal(resolve('GET', '/modules/wittyplay/play/abc/screenshot')?.op, 'getPlayScreenshot')
})

test('the player never builds an address of the server, or holds a token', () => {
  for (const f of [...FILES, '../Studio.tsx', '../Screen.tsx', '../transport.ts', '../EmulatorPlayer.tsx', '../emulator.ts']) {
    const src = read(f)
    for (const bad of ['posterUrl', 'mediaUrl(', 'serverBase', 'getToken', 'streamUrl', 'new WebSocket(', ' fetch(']) {
      const at = src.split('\n').findIndex((l) => l.includes(bad) && !l.trim().startsWith('//'))
      // emulator.ts only passes along the emulator host's own optional frame address (a view gives none).
      if (bad === 'mediaUrl(' && f === '../emulator.ts') continue
      assert.equal(at, -1, `${f} line ${at + 1} has ${bad}`)
    }
  }
})

test('a file of text goes to the host to save: a frame can not download it itself', async () => {
  const saved: unknown[][] = []
  useHost({ save: async (...a: unknown[]) => { saved.push(a); return { saved: true } } })
  assert.equal(await downloadBlob(new Blob(['{"a":1}'], { type: 'application/json' }), 'cheats.json'), true)
  assert.deepEqual(saved, [['cheats.json', 'application/json', '{"a":1}']])
  // The person said no.
  useHost({ save: async () => ({ saved: false }) })
  assert.equal(await downloadBlob(new Blob(['x'], { type: 'text/plain' }), 'x.txt'), false)
  // A host that fails is no crash.
  useHost({ save: async () => { throw new Error('no') } })
  assert.equal(await downloadBlob(new Blob(['x'], { type: 'text/plain' }), 'x.txt'), false)
})

test('a frame with no storage keeps this device’s choices until the page closes', () => {
  const g = globalThis as { localStorage?: unknown }
  const had = Object.getOwnPropertyDescriptor(g, 'localStorage')
  Object.defineProperty(g, 'localStorage', { configurable: true, get() { throw new DOMException('The operation is insecure.', 'SecurityError') } })
  try {
    assert.equal(load('wittyplay.touch'), null)
    save('wittyplay.touch', true)
    assert.equal(load('wittyplay.touch'), true)
    save('wittyplay.touch', null)
    assert.equal(load('wittyplay.touch'), null)
  } finally {
    if (had) Object.defineProperty(g, 'localStorage', had); else delete g.localStorage
  }
})
