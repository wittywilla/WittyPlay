#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// Puts the support files some cores need into the package's folders, bundled/<os>-<arch>/support/,
// where witty.json lists them. They aren't kept in git. They come from a folder that has them
// (the argument, or WITTYPLAY_SUPPORT_DIR), or else from the address they are published at, which
// is rebuilt from time to time. Either way a file is used only if it is the one builds.json pins.
//
//   node scripts/fetch-support.mjs [folder]

import { createHash } from 'node:crypto'
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const from = process.argv[2] || process.env.WITTYPLAY_SUPPORT_DIR || ''
const address = (name) => `https://buildbot.libretro.com/assets/system/${name}.zip`

const read = (file) => JSON.parse(readFileSync(join(root, file), 'utf8'))
const { support } = read('builds.json')
const platforms = [...new Set(read('witty.json').bundled.flatMap((b) => Object.keys(b.files ?? {})))]

const isPinned = (bytes, pin) =>
  bytes.length === pin.size && createHash('sha256').update(bytes).digest('hex') === pin.sha256

for (const pin of support) {
  const places = platforms.map((p) => join(root, 'bundled', p, 'support', `${pin.name}.zip`))
  let bytes = places.filter(existsSync).map((f) => readFileSync(f)).find((b) => isPinned(b, pin))
  if (!bytes) {
    if (from) {
      bytes = readFileSync(join(from, `${pin.name}.zip`))
    } else {
      const answer = await fetch(address(pin.name))
      if (!answer.ok) throw new Error(`${pin.name}: ${address(pin.name)} answered ${answer.status}`)
      bytes = Buffer.from(await answer.arrayBuffer())
    }
    if (!isPinned(bytes, pin)) {
      throw new Error(
        `${pin.name}: this isn't the file builds.json pins, so it wasn't used. ` +
          'Give a folder that has the pinned file: node scripts/fetch-support.mjs <folder>',
      )
    }
  }
  for (const [i, place] of places.entries()) {
    mkdirSync(dirname(place), { recursive: true })
    rmSync(place, { force: true })
    if (i === 0) writeFileSync(place, bytes)
    else copyFileSync(places[0], place)
  }
  console.log(`${pin.name}: in ${places.length} folders`)
}
