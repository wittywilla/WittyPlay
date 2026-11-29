// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// This module's stylesheets load for the whole of WittyMediaServer's web app, so a rule for one of the server's own
// Settings classes restyles every Settings page on the server, not only WittyPlay's. An old copy of the server's
// settings.css did that (wittywilla/WittyPlay#121): every page's title off to one side, the menu under the top bar.
// WittyPlay's settings pages use the server's classes as they are; a rule for one belongs in the server.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const web = fileURLToPath(new URL('.', import.meta.url))
const css = (d) => readdirSync(d).flatMap((f) => { const p = join(d, f); return statSync(p).isDirectory() ? css(p) : f.endsWith('.css') ? [p] : [] })

// The server's Settings frame: its menu, page, heads, strip of links and cards.
const HOST = /(^|[\s,>+~(])\.(set-(shell|nav|main|head|toc|card|back|help)|sm-(home|left|right|nav|row|rows|group-h))(?![\w-])/

test("no stylesheet restyles the server's Settings frame", () => {
  const found = []
  for (const f of css(web)) {
    const text = readFileSync(f, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    for (const m of text.matchAll(/([^{}]+)\{/g)) {
      const sel = m[1].trim()
      if (sel.startsWith('@')) continue
      // A rule scoped to WittyPlay's own part of a page (inside one of its classes) is its own business.
      for (const part of sel.split(',')) if (HOST.test(part) && !/\.(wplay|wps|play|games?|gm)[\w-]*/.test(part)) found.push(`${f.slice(web.length)}: ${part.trim()}`)
    }
  }
  assert.deepEqual(found, [])
})

// The Controllers page on its own is a layer over the whole window, the top bar included: a heading kept below the
// bar it covers left an empty band across the top. And the 0.9 server always sets --bar-space, so nothing falls back
// to the older --topbar-h.
test('the Controllers page heading sits at the top, and --bar-space has no old fallback', () => {
  const found = []
  for (const f of css(web)) {
    const text = readFileSync(f, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
    for (const m of text.matchAll(/\.wp-page \.wps-head\s*\{([^}]*)\}/g)) if (/top:\s*(?!0[;\s}]|0$)/.test(m[1])) found.push(`${f.slice(web.length)}: .wp-page .wps-head {${m[1]}}`)
    for (const m of text.matchAll(/var\(--bar-space,\s*var\(--topbar-h[^)]*\)?/g)) found.push(`${f.slice(web.length)}: ${m[0]}`)
  }
  assert.deepEqual(found, [])
})

// A shelf tile's title is clamped to two lines, and a clamped box is cut at its padding's edge: padding below it let
// half of a third line show under the two (TV mode, "240p Test Suite (PC… Engine)").
test('a shelf tile title has no padding below its clamped lines', () => {
  const text = readFileSync(join(web, 'app/shell/playChrome.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
  const rule = text.match(/\.wplay \.sdui-shelf \.card \.title,[^{]*\{([^}]*)\}/)
  assert.ok(rule, 'the shelf title rule is there')
  const pad = rule[1].match(/(?:^|;)\s*padding:\s*([^;]+)/)
  assert.ok(pad, 'it sets its padding')
  // padding: <block> <inline> [<bottom>]: only two values, the block one 0, means nothing below.
  const parts = []
  let depth = 0, cur = ''
  for (const ch of pad[1].trim()) {
    if (ch === '(') depth++
    if (ch === ')') depth--
    if (/\s/.test(ch) && depth === 0) { if (cur) parts.push(cur); cur = '' } else cur += ch
  }
  if (cur) parts.push(cur)
  assert.equal(parts.length, 2, `padding: ${pad[1]}`)
  assert.equal(parts[0], '0')
})

// On a touch screen of any width (a phone on its side, a tablet) what is pressed in WittyPlay's own frame is at least
// 44 high: the sizes chosen by the window's width gave a wide touch screen a pointer's 40px dock, 37px tabs and 40px
// layout switch, and a phone 40px bar buttons.
test('a touch screen of any width gets 44px things to press in WittyPlay', () => {
  const text = readFileSync(join(web, 'app/shell/playChrome.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
  const at = text.lastIndexOf('@media (pointer: coarse)')
  assert.ok(at > 0, 'no rules for a touch screen')
  const block = text.slice(at)
  const px = (re) => { const m = re.exec(block); return m ? parseInt(m[1], 10) : 0 }
  assert.ok(px(/--wp-dock:\s*clamp\((\d+)px/) >= 44, 'the dock')
  assert.ok(px(/\.play-sys\s*\{[^}]*min-block-size:\s*(\d+)px/) >= 44, 'the bar buttons')
  assert.ok(px(/\.tabs > a\s*\{[^}]*min-block-size:\s*(\d+)px/) >= 44, 'the tabs')
  assert.ok(px(/\.wplay-layout-switch button\s*\{[^}]*block-size:\s*(\d+)px/) >= 44, 'the layout switch')
  // The player's own two corner buttons, the game menu and hiding the touch controls.
  const play = readFileSync(join(web, 'play.css'), 'utf8')
  const corner = /@media \(pointer: coarse\) \{\s*\.wp-menu-btn, \.wp-touch-hide \{ width: (\d+)px; height: (\d+)px; \}/.exec(play)
  assert.ok(corner && +corner[1] >= 44 && +corner[2] >= 44, 'the corner buttons')
  // And nothing after it takes them back.
  assert.ok(!/min-block-size:\s*40px/.test(block), 'a 40px rule after the touch rules')
  // TV mode: a slider is 48 tall.
  assert.ok(/html\.tv-mode \.wp-slider input \{ height: 48px; \}/.test(play), 'a slider in TV mode')
})
