// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The game menu's tiles and its questions. A tile without a second line used to put its icon and title one line lower
// than the tile beside it (Fast forward next to Rewind), so the menu's rows looked ragged: every tile now keeps its
// second line, empty when it has none, and the tiles are laid out from the top.
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { renderToStaticMarkup } from 'react-dom/server.browser'
import { createElement } from 'react'
import { ConfirmPanel, Tile } from '../QuickMenu'

const css = readFileSync(new URL('../play.css', import.meta.url), 'utf8')

test('a tile without a second line keeps an empty one, hidden from screen readers', () => {
  const bare = renderToStaticMarkup(createElement(Tile, { id: 'ff', icon: 'ff', label: 'Fast forward' }))
  const full = renderToStaticMarkup(createElement(Tile, { id: 'rewind', icon: 'rewind', label: 'Rewind', sub: 'Off: press to turn on' }))
  assert.match(bare, /<b>Fast forward<\/b><small class="wp-tile-nosub" aria-hidden="true"> <\/small>/)
  assert.match(full, /<b>Rewind<\/b><small>Off: press to turn on<\/small>/)
  // The same parts in the same order, so both line up.
  const shape = (h: string) => h.replace(/>[^<]*</g, '><').replace(/ (aria-[a-z]+|class|data-tile|d)="[^"]*"/g, '')
  assert.equal(shape(bare), shape(full))
})

test('tiles are laid out from the top, never from the bottom', () => {
  const tileRules = [...css.matchAll(/(^|\n)([^{}\n]*\.wp-tile(?![-\w])[^{}]*)\{([^}]*)\}/g)].filter((m) => !/[:\[]|\.wp-tile\.|\.wp-tile\s+\S/.test(m[2].trim()))
  assert.ok(tileRules.length > 0, 'the .wp-tile rules')
  for (const m of tileRules) assert.doesNotMatch(m[3], /justify-content:\s*flex-end/, `.wp-tile pushes its contents down: ${m[2].trim()}`)
  assert.match(tileRules[0][3], /justify-content:\s*flex-start/)
})

test('Quit without saving asks first, with Cancel where focus starts', () => {
  const html = renderToStaticMarkup(createElement(ConfirmPanel, { title: 'Quit without saving?', text: 'Everything since your last save is lost.', confirm: 'Quit without saving', onConfirm: () => {}, onCancel: () => {} }))
  assert.match(html, /^<div class="wp-confirm" role="alertdialog" aria-modal="true" aria-labelledby="([^"]+)" aria-describedby="([^"]+)">/)
  const [, labelled, described] = html.match(/aria-labelledby="([^"]+)" aria-describedby="([^"]+)"/)!
  assert.ok(html.includes(`<h2 id="${labelled}">Quit without saving?</h2>`))
  assert.ok(html.includes(`<p id="${described}"`))
  const buttons = [...html.matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((m) => m[1])
  assert.deepEqual(buttons, ['Cancel', 'Quit without saving'])
  assert.match(html, /<button type="button" class="wp-btn danger"[^>]*>Quit without saving<\/button>/)
})
