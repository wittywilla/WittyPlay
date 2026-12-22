// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Builds the views of WittyPlay (views in witty.json) into the folders their `root` names: web/dist/<view>/ with an
// index.html, one script and one stylesheet. A view runs under strict content rules, so the page has no inline script
// or style and loads nothing from outside.
//
//   npm run build
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))

export const views = {
  player: { title: 'Game player', entry: 'web/app/views/player.tsx' },
  games: { title: 'Games', entry: 'web/app/views/games.tsx' },
  controllers: { title: 'Controllers', entry: 'web/app/views/controllers.tsx' },
  couch: { title: 'Couch mode', entry: 'web/app/views/couch.tsx' },
  store: { title: 'Games & emulators', entry: 'web/app/views/store.tsx' },
  metadata: { title: 'Game metadata', entry: 'web/app/views/metadata.tsx' },
  preferences: { title: 'My game settings', entry: 'web/app/views/preferences.tsx' },
  setup: { title: 'Games setup', entry: 'web/app/views/setup.tsx' },
}

const page = (title) => `<!doctype html>
<html lang="en" data-mode="dark">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover" />
    <title>${title}</title>
    <link rel="icon" href="data:," />
    <link rel="stylesheet" href="./app.css" />
    <script type="module" src="./app.js"></script>
  </head>
  <body>
    <div id="root"></div>
  </body>
</html>
`

/** Builds every view into `<out>/<view>/`. */
export async function buildViews(out = join(root, 'web/dist'), only = Object.keys(views)) {
  if (only.length === Object.keys(views).length) rmSync(out, { recursive: true, force: true })
  for (const name of only) {
    const v = views[name]
    const dir = join(out, name)
    rmSync(dir, { recursive: true, force: true })
    mkdirSync(dir, { recursive: true })
    await build({
      entryPoints: { app: join(root, v.entry) },
      outdir: dir,
      bundle: true,
      format: 'esm',
      platform: 'browser',
      target: ['es2022'],
      jsx: 'automatic',
      minify: !process.env.WP_UNMINIFIED,
      sourcemap: false,
      legalComments: 'none',
      loader: { '.txt': 'text', '.svg': 'dataurl', '.png': 'dataurl' },
      define: { 'process.env.NODE_ENV': '"production"' },
      logLevel: 'warning',
    })
    writeFileSync(join(dir, 'index.html'), page(v.title))
  }
  return out
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const only = process.argv.slice(2)
  await buildViews(undefined, only.length ? only : undefined)
  console.log('Built web/dist/' + (only.length ? only.join(', ') : Object.keys(views).join(', ')))
}
