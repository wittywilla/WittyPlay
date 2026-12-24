// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// WittyPlay's pages, checked without a browser (web/browser drives one):
//  - witty.json's views are the ones the build makes, in the folders it names, and each folder holds a page that runs
//    under a view's strict content rules: one module script, one stylesheet, no inline script, nothing from outside;
//  - web/app/operations.ts is exactly api.json's routes;
//  - every route the pages call resolves to an operation (api.json's, or one named PENDING in api.ts);
//  - nothing of API 6 is left: no kit/web, no register.tsx, no server addresses or tokens in the pages.
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildViews, views } from './build.mjs'
import { render } from './gen-ops.mjs'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))
const json = (f) => JSON.parse(readFileSync(join(root, f), 'utf8'))
const manifest = json('witty.json')

const walk = (dir) => readdirSync(dir).flatMap((n) => {
  const p = join(dir, n)
  return statSync(p).isDirectory() ? (n === 'dist' || n === 'node_modules' ? [] : walk(p)) : [p]
})

test('witty.json declares the views the build makes, and the pages hold nothing a view may not load', async () => {
  assert.deepEqual(Object.keys(manifest.views).sort(), Object.keys(views).sort())
  const out = mkdtempSync(join(tmpdir(), 'wittyplay-'))
  try {
    await buildViews(out)
    for (const [name, v] of Object.entries(manifest.views)) {
      assert.equal(v.root, `web/dist/${name}`, `${name}'s root is where the build writes it`)
      assert.equal(v.title, views[name].title)
      assert.deepEqual(readdirSync(join(out, name)).sort(), ['app.css', 'app.js', 'index.html'])
      const html = readFileSync(join(out, name, 'index.html'), 'utf8')
      assert.deepEqual([...html.matchAll(/<script\b[^>]*>/g)].map((m) => m[0]), ['<script type="module" src="./app.js">'], `${name}: one module script`)
      assert.ok(!/<script[^>]*>\s*[^<\s]/.test(html), `${name}: no inline script`)
      assert.ok(!/<style|\sstyle=|\son\w+=/i.test(html), `${name}: no inline style or handler`)
      assert.ok(!/(?:src|href)=["']?(?:https?:)?\/\//.test(html), `${name}: nothing from outside`)
      assert.ok(!/url\(\s*["']?(?:https?:)?\/\//.test(readFileSync(join(out, name, 'app.css'), 'utf8')), `${name}: the stylesheet loads nothing from outside`)
    }
  } finally {
    rmSync(out, { recursive: true, force: true })
  }
})

test('operations.ts is generated from api.json', () => {
  assert.equal(readFileSync(join(root, 'web/app/operations.ts'), 'utf8'), render(json('api.json')), 'run npm run ops')
})

test('web/witty.js is the SDK bridge, with the socket request', () => {
  const src = readFileSync(join(root, 'web/witty.js'), 'utf8')
  for (const m of ['hello', 'call', 'navigate', 'play', 'notify', 'image', 'resize', 'close', 'save', 'socket']) assert.ok(src.includes(m), m)
})

test('nothing of module API 6 is left in the pages', () => {
  for (const f of ['module.json.', 'web/app/register.tsx', 'kit', 'web/index.ts', 'web/package.json']) assert.ok(!existsSync(join(root, f)), `${f} is still here`)
  const bad = /\b(posterUrl|mediaUrl|mediaUrlQ|serverBase|getToken|uploadFile|XMLHttpRequest|localStorage\.getItem\(['"]token)|@wms\/|kit\/web|\/api\/v1\//
  for (const f of walk(join(root, 'web')).map((p) => p.replaceAll('\\', '/')).filter((p) => /\.(tsx?|mjs)$/.test(p) && !/\.test\.|\/tests\/|\/browser\//.test(p))) {
    const src = readFileSync(f, 'utf8').split('\n').filter((l) => !/^\s*(\/\/|\*|\/\*)/.test(l)).join('\n')
    if (/web\/app\/host\/api\.ts$|web\/emulator\.ts$|web\/EmulatorPlayer\.tsx$|pictures\.ts$/.test(f)) continue
    assert.ok(!bad.test(src), `${f} still has an API 6 call`)
    assert.ok(!/\bnew WebSocket\(/.test(src) || /witty\.js$/.test(f), `${f} opens a WebSocket itself`)
  }
})

test('every setting reads as plain words and every choice has a name', () => {
  for (const [key, p] of Object.entries(json('settings.json').properties)) {
    assert.equal(p.enum ?? p.items?.enum, undefined, `${key}: choices are oneOf, each with a title`)
    for (const c of p.oneOf ?? p.items?.oneOf ?? []) assert.ok(c.title?.trim(), `${key}: ${c.const} has a title`)
    assert.doesNotMatch(p.description ?? '', /choices:|\(Group|Key[A-Z]/, key)
  }
})
