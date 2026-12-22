// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Made-up answers for the store view (Games & emulators), in the shapes the module's handlers give
// (crates/wittyplay/src/api/{cores,custom,performance,gaming_settings,docker}.rs). Nothing here names a real game,
// console, emulator or machine; the console ids are the module's own.
import { LIBRARIES, console_ } from './common.mjs'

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

export const gamingView = (more = {}) => ({
  runner: 'wittyplay-game-runner', encoders: [], consoles: gamingConsoles(),
  cores: [installed(CORE_A1), installed(ref('testcore-c', 'Test core C'), 'system'), installed(ref('testcore-loose', 'Test loose core'), 'retroarch')],
  canDownload: true, coresDir: '/data/cores', systemDir: '/data/bios', running: 1, unpackedBytes: 2_147_483_648,
  gpu: { name: 'Test graphics card' }, biosFolder: 'BIOS', ...more,
})

const KEYS = ['gamingRegionOrder', 'gamingQuality', 'gamingMaxSessions', 'gamingMaxGpuSessions', 'gamingResolution', 'gamingMaxSpeed', 'gamingRewindMB', 'gamingRunAhead', 'gamingGpuFrames', 'gamingCoreFixes', 'gamingRunner', 'gamingUnpackGB', 'gamingUdpPort', 'gamingPublicIp', 'gamingStun']
export const settingsView = (set = {}) => ({ ...Object.fromEntries(KEYS.map((k) => [k, ''])), ...set })

/** GET and PUT /gaming/settings, keeping what is put as the module does. */
export function settingsRoutes(initial = {}) {
  const kept = { ...initial }
  return {
    getGamingSettings: () => settingsView(kept),
    putGamingSettings: ({ body }) => { Object.assign(kept, body); return settingsView(kept) },
  }
}

/** GET and PUT /libraries/{id}/region-order, keeping each library's own order as the module does. */
export function libraryRegionRoutes(own = {}, server = []) {
  const kept = { ...own }
  const view = ({ path }) => ({ order: kept[path.id] ?? null, server })
  return {
    getLibraryRegionOrder: view,
    putLibraryRegionOrder: ({ path, body }) => { kept[path.id] = body.order; return view({ path }) },
  }
}

const profile = (id, label, for_, settings = {}) => ({ id, label, for: for_, examples: `Test machine ${id}`, does: `What ${label} does.`, settings })
export const PROFILES = [
  profile('lightest', 'Very light', 'Small computers', { gamingResolution: 'native', gamingRunAhead: '0', gamingRewindMB: '0', gamingQuality: 'low', gamingMaxSessions: '1', gamingMaxGpuSessions: '1', gamingMaxSpeed: '2' }),
  profile('light', 'Light', 'Four cores', { gamingQuality: 'low', gamingMaxSessions: '1' }),
  profile('balanced', 'Balanced', 'Six cores'),
  profile('high', 'High quality', 'Eight cores', { gamingQuality: 'high', gamingResolution: 'up', gamingMaxSessions: '4' }),
]
export const profilesView = (chosen = '', recommended = 'light') => ({ chosen, inUse: chosen || 'balanced', recommended, why: '4 processor threads.', profiles: PROFILES })
export function profileRoutes(chosen = '') {
  return {
    listPerformanceProfiles: profilesView(chosen),
    putPerformanceProfile: ({ path }) => profilesView(path.id === 'auto' ? '' : path.id),
  }
}

/** GET /gaming/custom with custom cores off. */
export const customStatus = (more = {}) => ({
  enabled: false, canEnable: true, needsSwitch: false, sandbox: 'a test sandbox', haveRunner: true, platform: 'Linux (x86-64)', libraryExt: '.so', maxUploadMB: 512,
  coresDir: '/data/cores', systemDir: '/data/bios', cores: [], consoles: [], placed: [], audit: [], padChoices: [{ id: 'nes', name: 'Test console A' }, { id: 'gb', name: 'Test console B' }],
  otherCores: [{ id: 'testcore-a', name: 'Test core A1' }], ...more,
})

/** The routes every part of the gaming page asks for. */
export const gamingRoutes = ({ gaming = gamingView(), settings = {}, custom = customStatus(), chosen = '' } = {}) => ({
  listGameLibraries: LIBRARIES,
  getGaming: gaming,
  ...settingsRoutes(settings),
  ...profileRoutes(chosen),
  listCoreFixes: { on: true, fixes: [{ id: 'test-fix', title: 'A test fix', about: 'Corrects a test thing.', cores: ['testcore-a'] }] },
  getCustomCores: custom,
  listGameConsoles: gamingConsoles(),
})

// Standalone emulators (api/docker.rs and the wittyplay-emulators crate).
export const dockerStatus = (more = {}) => ({ enabled: true, runtime: 'docker', available: true, host: 'unix:///var/run/docker.sock', apiVersion: '1.47', os: 'linux', arch: 'amd64', cpus: 8, memoryMB: 16384, local: { available: true }, desktop: { available: false, why: 'No desktop here.' }, containers: 0, ...more })
export const diagnostics = () => ({ host: { os: 'linux', arch: 'amd64', cpus: 8, memoryMB: 16384 }, checks: [{ id: 'docker', label: 'Docker', state: 'ok', detail: 'It answers.' }, { id: 'gpu', label: 'Graphics card', state: 'warn', detail: 'None for containers.' }] })
const field = (key, kind, label, def, more = {}) => ({ key, kind, label, default: def, scope: 'admin', ...more })
export const BACKEND_SCHEMA = [
  field('docker.enabled', 'toggle', 'Standalone emulators', false, { help: 'Off until you turn it on.' }),
  field('docker.runtime', 'choice', 'Where they run', 'docker', { choices: [{ value: 'docker', label: 'In a Docker container' }, { value: 'local', label: 'In the local sandbox' }] }),
  field('docker.network', 'toggle', 'Containers may use the network', false),
  field('docker.maxContainers', 'number', 'Games at once', 2, { min: 1, max: 16 }),
  field('docker.memoryMB', 'number', 'Memory for each, in MB', 4096),
]
export const backendSettings = (settings = {}) => ({ settings, schema: BACKEND_SCHEMA, backends: ['docker', 'local'] })

export const emulator = (more = {}) => ({
  id: 'testemu', name: 'Test emulator', systems: ['ps2'], license: 'GPL-3.0', licenseUrl: 'https://example.org/licence', upstream: 'https://example.org/testemu', version: '2.0',
  stream: 'pipe', requires: { memoryMB: 4096, cpus: 4, gpu: true }, downloadBytes: 52_000_000, updateAvailable: false, installable: true, runnable: false, needsBios: true,
  bios: [{ name: 'testbios/emu.bin', present: false, note: 'Needed to start.' }], ...more,
})
export const INSTALLED = { id: 'testemu', version: '1.9', sha256: 'd'.repeat(64), source: 'download', installedAt: 1_700_000_000 }
export const job = (state = 'running', more = {}) => ({ id: 'testemu', state, phase: 'downloading', got: 26_000_000, total: 52_000_000, started: '2026-12-01T10:00:00Z', ...more })
export const session = (more = {}) => ({ id: 's1', emulator: 'testemu', name: 'Test emulator', backend: 'docker', userId: '2', mine: false, itemId: 301, title: 'Test game', started: '2026-12-01T10:00:00Z', state: 'running', viewers: 1, ...more })

export const emulatorRoutes = (more = {}) => ({
  getDockerStatus: dockerStatus(), getDockerDiagnostics: diagnostics(), getDockerSettings: backendSettings({ 'docker.enabled': true }), listDockerEmulators: [emulator()],
  getDockerOwn: { own: [], max: 32 }, listDockerSessions: [], listGameUsers: [{ id: '2', name: 'sam', displayName: 'Sam' }], ...more,
})
