// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Rules of WittyPlay's own stylesheets that a person would miss.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const web = fileURLToPath(new URL('.', import.meta.url))
const css = (d) => readdirSync(d).flatMap((f) => { const p = join(d, f); return statSync(p).isDirectory() ? css(p) : f.endsWith('.css') ? [p] : [] })

// The mapping page is a layer over the whole window, the top bar included: a heading kept below the
// bar it covers left an empty band across the top. And the 0.9 server always sets --bar-space, so nothing falls back
// to the older --topbar-h.
test('the mapping page heading sits at the top, and --bar-space has no old fallback', () => {
  const found = []
  for (const f of css(web)) {
    const text = readFileSync(f, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    for (const m of text.matchAll(/\.wp-page \.wps-head\s*\{([^}]*)\}/g)) if (/top:\s*(?!0[;\s}]|0$)/.test(m[1])) found.push(`${f.slice(web.length)}: .wp-page .wps-head {${m[1]}}`)
    for (const m of text.matchAll(/var\(--bar-space,\s*var\(--topbar-h[^)]*\)?/g)) found.push(`${f.slice(web.length)}: ${m[0]}`)
  }
  assert.deepEqual(found, [])
})

// On a touch screen of any width (a phone on its side, a tablet) what is pressed over a game is at least 44 high.
test('a touch screen of any width gets 44px things to press over a game', () => {
  // The player's own two corner buttons, the game menu and hiding the touch controls.
  const play = readFileSync(join(web, 'play.css'), 'utf8')
  const corner = /@media \(pointer: coarse\) \{\s*\.wp-menu-btn, \.wp-touch-hide \{ width: (\d+)px; height: (\d+)px; \}/.exec(play)
  assert.ok(corner && +corner[1] >= 44 && +corner[2] >= 44, 'the corner buttons')
  // TV mode: a slider is 48 tall.
  assert.ok(/html\.tv-mode \.wp-slider input \{ height: 48px; \}/.test(play), 'a slider in TV mode')
})
