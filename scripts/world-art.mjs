// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// node scripts/world-art.mjs <folder>: the world of games for apps that draw it themselves. Writes world.json (themes,
// accents, what a person starts with, and each console's colour and form) and a plain SVG of each console's machine,
// with its colours in it. The drawings are the web view's own (web/app/world/art.tsx), so every app shows the same.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { build } from 'esbuild'

const out = process.argv[2]
if (!out) { console.error('usage: node scripts/world-art.mjs <folder>'); process.exit(64) }
const here = mkdtempSync(join(process.cwd(), '.world-art-'))
try {
  await build({ stdin: { contents: `export * from './web/app/world/art.tsx'; export { createElement } from 'react'; export { renderToStaticMarkup } from 'react-dom/server'`, resolveDir: process.cwd(), loader: 'ts' }, bundle: true, format: 'cjs', platform: 'node', jsx: 'automatic', outfile: join(here, 'art.cjs') })
  const { default: art } = await import(pathToFileURL(join(here, 'art.cjs')))
  const hex = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16))
  const mix = (a, b, part) => '#' + hex(a).map((x, i) => Math.round(x * part + hex(b)[i] * (1 - part)).toString(16).padStart(2, '0')).join('')
  // The same shades as .w-machine in world.css.
  const shades = (c) => ({ b: c, l: mix(c, '#ffffff', 0.58), d: mix(c, '#06081c', 0.66), k: mix(c, '#10122b', 0.16), g: mix(c, '#0d2230', 0.34), w: '#ffffff' })
  const world = JSON.parse(readFileSync('web/app/world/themes.json', 'utf8'))
  mkdirSync(join(out, 'consoles'), { recursive: true })
  const consoles = {}
  for (const id of Object.keys(art.HUES)) {
    const s = shades(art.HUES[id])
    const svg = art.renderToStaticMarkup(art.createElement(art.ConsoleArt, { c: { id, media: '', name: id } })).match(/<svg[\s\S]*<\/svg>/)[0]
      .replace(/var\(--(\w)\)/g, (_, v) => s[v]).replace(/ class="w-machine-shade"/g, ' opacity=".22"').replace(/ (class|style|aria-hidden|focusable)="[^"]*"/g, '')
    writeFileSync(join(out, 'consoles', id + '.svg'), svg.includes('xmlns=') ? svg : svg.replace('<svg', '<svg xmlns="http://www.w3.org/2000/svg"'))
    consoles[id] = { colour: art.HUES[id], form: art.formOf({ id, media: '', name: id }) }
  }
  writeFileSync(join(out, 'world.json'), JSON.stringify({ ...world, consoles }, null, 2) + '\n')
  console.log(`${Object.keys(consoles).length} consoles in ${out}`)
} finally { rmSync(here, { recursive: true, force: true }) }
