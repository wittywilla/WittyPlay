#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// Puts the starter games into the package's folders, bundled/<os>-<arch>/starter/, where witty.json lists them:
// the games, their licenses, and the exact source of everything whose license asks for it. All of it is pinned by
// hash in starter.json and none of it is kept in git.
//
// With WITTYPLAY_STARTER_CORE=1 (the packages' builds), or in CI, it also builds the core for this computer from
// its source and pins the file it made in native.json, which the module and its game runner are built with. So it
// runs before they are built. Without that, the package has the games and no core.
//
//   node scripts/starter.mjs

import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const cache = join(root, '.starter-cache')
const read = (file) => JSON.parse(readFileSync(join(root, file), 'utf8'))
const { core, games } = read('starter.json')
const platforms = [...new Set(read('witty.json').bundled.flatMap((b) => Object.keys(b.files ?? {})))]
const sum = (bytes) => createHash('sha256').update(bytes).digest('hex')

/** The pinned file, from the cache or else its address. */
async function pinned({ file, url, sha256 }) {
  const kept = join(cache, file)
  if (existsSync(kept) && sum(readFileSync(kept)) === sha256) return kept
  const answer = await fetch(url)
  if (!answer.ok) throw new Error(`${url} answered ${answer.status}`)
  const bytes = Buffer.from(await answer.arrayBuffer())
  if (sum(bytes) !== sha256) throw new Error(`${file}: ${url} gave sha256 ${sum(bytes)}, and starter.json wants ${sha256}`)
  mkdirSync(cache, { recursive: true })
  writeFileSync(kept, bytes)
  return kept
}

const os = { linux: 'linux', darwin: 'macos', win32: 'windows' }[process.platform]
const [arch, packageArch] = { x64: ['x86_64', 'x64'], arm64: ['aarch64', 'arm64'], arm: ['arm', 'armv7'] }[process.arch] ?? []
const here = `${os}-${packageArch}`
const extension = { linux: 'so', macos: 'dylib', windows: 'dll' }[os]

/** Builds the core from its source and gives the file. The list of files is the one its own makefile has. */
function build(archive) {
  const work = mkdtempSync(join(tmpdir(), 'wittyplay-core-'))
  execFileSync('tar', ['-xzf', basename(archive), '-C', work], { cwd: dirname(archive), stdio: 'inherit' })
  const top = join(work, core.source.url.replace(/^.*\/archive\//, `${core.id}-libretro-`).replace('.tar.gz', ''))
  const common = readFileSync(join(top, 'Makefile.common'), 'utf8')
  // The first two lists, and the libretro helpers; the link cable over a network is left out (a game's room has none).
  const listed = (name) => [...common.split('ifeq ($(HAVE_NETWORK),1)')[0].matchAll(new RegExp(`${name}\\s*:=((?:.*\\\\\\n)*.*)`, 'g'))]
  const paths = (text) => [...text.matchAll(/\$\((CORE_DIR|LIBRETRO_COMM_DIR)\)\/(\S+\.c(?:pp)?)/g)].map(([, dir, file]) =>
    join(top, 'libgambatte', dir === 'CORE_DIR' ? 'src' : 'libretro-common', file))
  const c = [...paths(listed('SOURCES_C')[0]?.[1] ?? ''), ...paths(common.split('ifneq ($(STATIC_LINKING), 1)')[1] ?? '')]
  const cpp = paths(listed('SOURCES_CXX')[0]?.[1] ?? '')
  if (c.length < 10 || cpp.length < 25) throw new Error(`Gambatte's list of files wasn't read: ${c.length} C, ${cpp.length} C++`)
  const lib = join(top, 'libgambatte')
  const includes = ['src', 'include', '../common', '../common/resample', 'libretro', 'libretro-common/include'].map((i) => `-I${join(lib, i)}`)
  const windows = os === 'windows'
  const cc = process.env.CC || (windows ? 'clang' : 'cc')
  const cxx = process.env.CXX || (windows ? 'clang++' : 'c++')
  const mac = os === 'macos' ? ['-mmacosx-version-min=11.0'] : []
  const flags = ['-O2', '-DNDEBUG', '-D__LIBRETRO__', '-DHAVE_STDINT_H', '-DHAVE_INTTYPES_H', '-DCC_RESAMPLER_NO_HIGHPASS',
    '-DVIDEO_RGB565', ...(windows ? ['-D_CRT_SECURE_NO_DEPRECATE'] : ['-fPIC']), ...mac, ...includes]
  // Microsoft's own headers need C++14.
  const objects = [...c, ...cpp].map((file, i) => {
    const object = join(work, `${i}.o`)
    const isC = file.endsWith('.c')
    execFileSync(isC ? cc : cxx, [...flags, ...(isC ? [] : [windows ? '-std=c++14' : '-std=c++98', '-fno-exceptions', '-fno-rtti']), '-c', file, '-o', object], { stdio: 'inherit' })
    return object
  })
  const out = join(work, `${core.id}_libretro.${extension}`)
  const script = join(lib, 'libretro', 'link.T')
  const link = {
    linux: ['-shared', '-Wl,--no-undefined', `-Wl,--version-script=${script}`],
    macos: ['-dynamiclib', `-Wl,-install_name,@rpath/${core.id}_libretro.dylib`, ...mac],
    windows: ['-shared'],
  }[os]
  const whole = os === 'linux' ? ['-static-libstdc++', '-static-libgcc'] : []
  const linked = (extra) => execFileSync(cxx, [...link, ...extra, ...objects, '-o', out], { stdio: 'pipe' })
  try {
    linked(whole)
  } catch (e) {
    if (!whole.length) throw new Error(String(e.stderr || e))
    // No static C++ library on this system: the core then needs the system's, as other cores do.
    console.warn("starter: there is no static C++ library here; the core uses the system's")
    linked([])
  }
  return { out, work }
}

/** Names the file that was built in native.json, in place of the download server's build of the same name. */
function pin(bytes) {
  const file = join(root, 'native.json')
  const list = JSON.parse(readFileSync(file, 'utf8'))
  const name = `${core.id}_libretro.${extension}`
  const entry = { name, sha256: sum(bytes), os, arch, kind: 'library', size: bytes.length }
  const at = list.findIndex((p) => p.name === name && p.os === os && p.arch === arch)
  if (at < 0) list.push(entry)
  else list[at] = entry
  writeFileSync(file, `${JSON.stringify(list, null, 2)}\n`)
}

const coreSource = await pinned(core.source)
const files = []
for (const g of games) files.push({ ...g, rom: await pinned(g.rom), source: await pinned(g.source) })

const index = {
  core: core.id,
  games: games.map(({ id, title, license, home, rom }) => ({ id, title, license, home, file: rom.file })),
}
for (const platform of platforms) {
  const to = join(root, 'bundled', platform, 'starter')
  rmSync(to, { recursive: true, force: true })
  for (const dir of ['games', 'sources', 'licenses', 'core']) mkdirSync(join(to, dir), { recursive: true })
  writeFileSync(join(to, 'index.json'), `${JSON.stringify(index, null, 2)}\n`)
  for (const g of files) {
    copyFileSync(g.rom, join(to, 'games', basename(g.rom)))
    copyFileSync(g.source, join(to, 'sources', basename(g.source)))
    copyFileSync(join(root, 'licenses', 'starter', `${g.id}.txt`), join(to, 'licenses', `${g.id}.txt`))
  }
  copyFileSync(coreSource, join(to, 'sources', basename(coreSource)))
  copyFileSync(join(root, 'licenses', 'starter', `${core.id}.txt`), join(to, 'licenses', `${core.id}.txt`))
  writeFileSync(join(to, 'core', 'README.txt'), `${core.name}, built from ${core.home} at ${core.version}. The source is in ../sources.\n`)
}
console.log(`starter: ${games.length} games in ${platforms.length} folders`)

if (process.env.WITTYPLAY_STARTER_CORE === '1' || process.env.CI === 'true') {
  if (!arch || !os || !platforms.includes(here)) {
    console.warn(`starter: no core for ${process.platform} ${process.arch}: its packages aren't listed`)
  } else {
    const { out, work } = build(coreSource)
    const bytes = readFileSync(out)
    writeFileSync(join(root, 'bundled', here, 'starter', 'core', basename(out)), bytes, { mode: 0o755 })
    pin(bytes)
    rmSync(work, { recursive: true, force: true })
    console.log(`starter: built ${basename(out)} for ${here}, ${bytes.length} bytes, sha256 ${sum(bytes)}`)
  }
}
