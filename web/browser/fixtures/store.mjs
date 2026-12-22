// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Made-up consoles and cores for the core picker, in the shapes the module's handlers give
// (crates/wittyplay/src/api). Nothing here names a real game,
// console, emulator or machine; the console ids are the module's own.
import { console_ } from './common.mjs'

const platform = (os, build, draws, more = {}) => ({ os, build, draws, ...more })
/** How a core does here and on each server system (platforms.rs CoreSupport). */
export const support = (draws = 'cpu', build = true) => ({
  here: platform('linux', build, build ? draws : 'none'),
  platforms: [platform('linux', build, build ? draws : 'none'), platform('windows', true, draws), platform('macos', false, 'none')],
})

const ref = (id, name, license = 'GPL-2.0') => ({ id, name, license })
export const CORE_A1 = ref('testcore-a', 'Test core A1')
export const CORE_A2 = ref('testcore-a2', 'Test core A2', 'MIT')
export const CORE_B = ref('testcore-b', 'Test core B', 'MPL-2.0')

export const installed = (core, source = 'installed') => ({ ...core, source, sha256: 'a'.repeat(64), installedAt: 1_700_000_000 })

const view = (id, name, short, more = {}) => ({ ...console_(id, name, short), library: '7', logoName: name, pad: { face: [], meta: [] }, extensions: [`.${id}`], ...more })

/** The gaming view's consoles (consoles.rs ConsoleView): one ready, one needing a core, one needing a BIOS. */
export const gamingConsoles = () => [
  view('nes', 'Test console A', 'A', {
    totalGames: 12, ready: true, installed: [installed(CORE_A1)], cores: [CORE_A1, CORE_A2], playsOn: 'testcore-a',
    coreSupport: { 'testcore-a': support('gpu'), 'testcore-a2': support('cpu') }, coreAbout: { 'testcore-a': { strength: 'accuracy', about: 'The careful one.' } },
    software: true, softwareWhy: 'no-card',
  }),
  view('gb', 'Test console B', 'B', {
    totalGames: 3, ready: false, reason: 'core', message: 'Needs a core installed.', installed: [], cores: [CORE_B],
    coreSupport: { 'testcore-b': support('cpu') },
    bios: [{ file: 'testbios/b.bin', for: 'Starts the console', required: false }],
  }),
  view('snes', 'Test console C', 'C', {
    totalGames: 1, ready: true, installed: [installed(ref('testcore-c', 'Test core C'), 'system')], cores: [ref('testcore-c', 'Test core C')], playsOn: 'testcore-c',
    blocked: 'testbios/c.bin',
    bios: [{ file: 'testbios/c.bin', for: 'The console cannot start without it', required: true }, { file: 'testbios/c2.bin', for: 'A second region', required: false }],
    biosFound: ['testbios/c2.bin'],
    biosFiles: [{ file: 'testbios/c2.bin', region: 'europe', using: true, from: 'Test console C/BIOS' }],
  }),
  view('genesis', 'Test console D', 'D', {
    totalGames: 2, ready: false, reason: 'unavailable', unavailable: 'Test console D cannot be played yet.', installed: [], cores: [],
  }),
  view('gba', 'Test console E', 'E', { totalGames: 0, ready: false, reason: 'core', message: 'Needs a core installed.', installed: [], cores: [ref('testcore-e', 'Test core E')], coreSupport: { 'testcore-e': support('cpu') } }),
]
