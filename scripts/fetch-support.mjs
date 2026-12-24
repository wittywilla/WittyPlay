#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// Puts the support files some cores need into the package's folders, bundled/<os>-<arch>/support/,
// where witty.json lists them. They aren't kept in git. They come from a folder that has them
// (the argument, or WITTYPLAY_SUPPORT_DIR), or else from the address they are published at. The files there
// are rebuilt now and then under the same name, so the pinned one may be gone from it. Either way a file is
// used only if it is the one builds.json pins.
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

const sum = (bytes) => createHash('sha256').update(bytes).digest('hex')
const isPinned = (bytes, pin) => bytes.length === pin.size && sum(bytes) === pin.sha256

/** The file at the address it is published at, or why there is none. */
async function published(pin) {
  try {
    const answer = await fetch(address(pin.name))
    if (answer.ok) return { bytes: Buffer.from(await answer.arrayBuffer()) }
    return { why: `answered ${answer.status}` }
  } catch (e) {
    return { why: `can't be reached (${e.cause?.message ?? e.message})` }
  }
}

/** The pinned file: from the packages' folders, the folder given, or else its address. Stops with one line. */
async function pinned(pin, places) {
  const here = places.filter(existsSync).map((f) => readFileSync(f)).find((b) => isPinned(b, pin))
  if (here) return here
  const tried = []
  const look = (where, { bytes, why }) => {
    if (bytes && isPinned(bytes, pin)) return bytes
    tried.push(bytes ? `${where} is ${bytes.length} bytes, sha256 ${sum(bytes)}` : `${where} ${why}`)
  }
  let found
  if (from) {
    const file = join(from, `${pin.name}.zip`)
    found = look(file, existsSync(file) ? { bytes: readFileSync(file) } : { why: "isn't there" })
  }
  found ??= look(address(pin.name), await published(pin))
  if (found) return found
  console.error(
    `${pin.name}: no file fits builds.json, which wants ${pin.size} bytes, sha256 ${pin.sha256}; ${tried.join('; ')}. ` +
      'Give a folder that has it: WITTYPLAY_SUPPORT_DIR=<folder>',
  )
  process.exit(1)
}

for (const pin of support) {
  const places = platforms.map((p) => join(root, 'bundled', p, 'support', `${pin.name}.zip`))
  const bytes = await pinned(pin, places)
  for (const [i, place] of places.entries()) {
    mkdirSync(dirname(place), { recursive: true })
    rmSync(place, { force: true })
    if (i === 0) writeFileSync(place, bytes)
    else copyFileSync(places[0], place)
  }
  console.log(`${pin.name}: in ${places.length} folders`)
}
