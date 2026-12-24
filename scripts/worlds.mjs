// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// node scripts/worlds.mjs [--check]: puts the themes of the world of games (web/app/world/themes.json) into screens.json,
// where TVs, headsets and native apps read them. So a theme is written once. --check only says whether they are the same.
import { readFileSync, writeFileSync } from 'node:fs'

const { themes } = JSON.parse(readFileSync('web/app/world/themes.json', 'utf8'))
const old = readFileSync('screens.json', 'utf8')
const screens = JSON.parse(old)
const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16))
const mix = (a, b, part) => '#' + rgb(a).map((x, i) => Math.round(x * (1 - part) + rgb(b)[i] * part).toString(16).padStart(2, '0')).join('')

const world = screens.worlds.find((w) => w.id === 'games')
world.themes = themes.map((t) => ({
  id: t.id, label: t.name, scheme: t.mode,
  seeds: {
    bg: t.surface, bg2: t.surfaceRaised, bg3: t.field, bg4: mix(t.field, t.text, 0.14),
    fg: t.text, fg2: mix(t.text, t.textMuted, 0.5), fg3: t.textMuted,
    accent: t.accent, danger: t.danger, ok: t.ok, warn: t.warn,
  },
  radius: t.radius, controlRadius: t.scene === 'pocket' || t.scene === 'arcade' ? t.radius : 24, focusWidth: 3,
  body: t.scene === 'pocket' ? 'mono' : 'plain', heading: t.scene === 'pocket' ? 'mono' : 'plain',
  // The lights are laid over the page's own colour at less than their strength, so that words stay easy to read on them.
  background: t.scene === 'plain' ? { kind: 'plain' } : { kind: 'glow', colours: t.glows.map((g) => mix(t.surface, g, 0.6)), moves: t.scene !== 'paper' && t.scene !== 'pocket' },
  values: { scene: t.scene },
}))
const next = JSON.stringify(screens, null, 2) + '\n'
if (process.argv.includes('--check')) {
  if (next !== old) { console.error('screens.json has other themes than web/app/world/themes.json: run node scripts/worlds.mjs'); process.exit(1) }
} else writeFileSync('screens.json', next)
