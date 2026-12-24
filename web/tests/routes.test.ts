// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The player's calls to the module and what a frame can do with a file. Every route the player's files write down (by method
// and path, as the old pages called them) must be a route of api.json, or the
// call would fail in the view with "is not a route this module has".
import test from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { resolve } from '../app/api'
import { useHost } from '../app/bridge'
import { safeName, saveData, saveRoute } from '../app/host/download'

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const FILES = ['../Player.tsx', '../Panels.tsx', '../Osd.tsx', '../settings.ts', '../saves.ts', '../app/pages/Games.tsx', '../app/pages/games/emulatorsApi.ts', '../app/pages/games/EmulatorPlay.tsx', '../app/pages/games/CorePicker.tsx', '../app/pages/CustomCores.tsx', '../app/pages/games/consoles.tsx']

// The method a call names, with the path after it: api.get('/x'), api.post(`/x`), host.request('PUT', '/x'), host.upload('POST', `/x`).
function calls(raw: string): { method: string; path: string; where: string }[] {
  const src = raw.replace(/\$\{(?:[^{}`]|\{[^{}`]*\})*\}/g, (m) => (m === '${M}' ? m : m.startsWith('${query(') ? '' : '1'))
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
  for (const f of [...FILES, '../Studio.tsx', '../Screens.tsx', '../transport.ts', '../EmulatorPlayer.tsx', '../emulator.ts']) {
    const src = read(f)
    for (const bad of ['posterUrl', 'mediaUrl(', 'serverBase', 'getToken', 'streamUrl', 'new WebSocket(', ' fetch(']) {
      const at = src.split('\n').findIndex((l) => l.includes(bad) && !l.trim().startsWith('//'))
      // emulator.ts only passes along the emulator host's own optional frame address (a view gives none).
      if (bad === 'mediaUrl(' && f === '../emulator.ts') continue
      assert.equal(at, -1, `${f} line ${at + 1} has ${bad}`)
    }
  }
})

test('a file the page made goes to the host to save, and what a route makes is named by its operation', async () => {
  const saved: unknown[] = []
  useHost({ save: async (f: unknown) => { saved.push(f); return { saved: true } } })
  assert.equal(await saveData('a/b: cheats.json', 'application/json;charset=utf-8', '{"a":1}'), true)
  assert.equal(await saveRoute('game.wpstate', 'application/octet-stream', '/modules/wittyplay/games/3/saves/2/file'), true)
  assert.deepEqual(saved, [
    { name: 'a_b_ cheats.json', type: 'application/json; charset=utf-8', data: '{"a":1}' },
    { name: 'game.wpstate', type: 'application/octet-stream', operationId: 'exportGameSave', path: { id: '3', slot: '2' } },
  ])
  // A recorder's type has its codecs, which the host does not take.
  await saveData('clip.webm', 'video/webm;codecs=vp9,opus', new Blob(['x']))
  assert.equal((saved[2] as { type: string }).type, 'video/webm')
  // The person said no.
  useHost({ save: async () => ({ saved: false }) })
  assert.equal(await saveData('x.txt', 'text/plain', 'x'), false)
  assert.equal(safeName('x'.repeat(200) + '.state').length, 120)
  assert.match(safeName('x'.repeat(200) + '.state'), /\.state$/)
})

// The routes that were PENDING, wherever a page calls them. (The browser suite's made-up host refuses any other
// call that is no route of api.json.)
test('every call of a game’s edit and artwork, a library’s scan, the people or the secrets is a route of api.json', () => {
  const root = new URL('../app/', import.meta.url)
  const bad: string[] = []
  let seen = 0
  for (const f of readdirSync(root, { recursive: true }) as string[]) {
    if (!/\.tsx?$/.test(f) || /(^|\/)(api|operations)\.ts$/.test(f)) continue
    for (const c of calls(readFileSync(new URL(f, root), 'utf8'))) {
      if (!/^(\/modules\/wittyplay)?\/(items|libraries|users|secrets)\b/.test(c.path)) continue
      seen++
      if (!resolve(c.method, c.path)) bad.push(`${f}: ${c.method} ${c.path}`)
    }
  }
  assert.ok(seen >= 1, `only ${seen} calls found: the scan lost its way`)
  assert.deepEqual(bad, [])
})
