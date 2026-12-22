// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Standalone emulators (WittyPlay's Docker backend, the module's docs/DOCKER-BACKEND.md): what
// the server says about them, and the parts of the pages with no page in them, so they can be
// tested on their own (emulatorsLogic.test.mjs). The requests themselves are in emulatorsApi.ts.

// ---- what the server says ----

export type FieldChoice = { value: string; label: string }
// One setting, as the server describes it. The forms are drawn from these, so a setting the
// module adds later shows up with no change here.
export type Field = {
  key: string; kind: 'toggle' | 'number' | 'text' | 'choice' | 'map'
  label: string; help?: string; default: unknown
  min?: number; max?: number; step?: number
  choices?: FieldChoice[]
  scope: 'admin' | 'user'
  mapOf?: 'toggle' | 'choice' | 'text'; mapKeys?: FieldChoice[]
  // A heading the setting goes under (the section of the emulator's own file), and whether it's
  // one most people never need. A schema generated from an emulator's real settings has hundreds.
  group?: string; advanced?: boolean
}
export type Values = Record<string, unknown>

export type DockerStatus = {
  enabled: boolean; runtime: 'docker' | 'local' | 'host'
  available: boolean; host: string; apiVersion?: string; os?: string; arch?: string; rootless?: boolean; error?: string
  local: { available: boolean; why?: string }
  // An emulator on this computer's own desktop: a Mac or Windows. Missing from an older WittyPlay.
  desktop?: { available: boolean; why?: string }
  containers: number
}
export type DiagnosticCheck = { id: string; label: string; state: 'ok' | 'warn' | 'fail' | 'off'; detail: string }
export type Diagnostics = { host: { os: string; arch: string; cpus: number; memoryMB: number }; checks: DiagnosticCheck[] }
export type BackendSettings = { settings: Values; schema: Field[]; backends: string[] }

export type InstallJob = {
  id: string; state: 'running' | 'done' | 'failed' | 'cancelled'
  phase: 'downloading' | 'verifying' | 'unpacking' | 'done'
  got: number; total: number; resumed?: number; error?: string; started: string
}
export type CatalogueEntry = {
  id: string; name: string; systems: string[]; license: string; licenseUrl?: string; upstream: string
  version: string; nonCommercial?: boolean; experimental?: boolean; needsBios?: boolean
  stream: 'pipe' | 'kasmvnc'
  requires?: { memoryMB?: number; cpus?: number; gpu?: boolean }
  downloadBytes?: number
  installed?: { id: string; version: string; sha256: string; source: string; installedAt: number }
  updateAvailable: boolean
  installable: boolean; why?: string
  runnable: boolean; whyNot?: string
  job?: InstallJob
  bios?: { name: string; present: boolean; note?: string }[]
  // Never downloaded: the administrator installs it and adds it (ManualEmulator.tsx).
  manual?: { download: string; notes?: string }
}

// What the page shows about adding an emulator installed by hand.
export type ManualView = {
  download: string; notes?: string; programs?: string[]; dropFolder?: string; file?: string; system: string
  detected?: { program: string; dir: string; entry: string; version?: string }
  installed?: { id: string; version: string; source: string; installedAt: number }
}

export type SettingsScope = 'admin' | 'user' | 'game'
export type EmulatorSettingsView = {
  emulator: string; name: string; schema: Field[]
  admin: Values; user: Values; game?: Values; effective: Values
  canAdmin: boolean
}

export type RunningSession = {
  id: string; emulator: string; name: string; backend: string; userId: string; userName?: string; mine: boolean; itemId: number; title: string
  started: string; state: 'running' | 'paused'; viewers: number
}

// What a game's page is told: the emulators that could play it.
export type GameEmulator = { id: string; name: string; version: string; stream: string; experimental?: boolean; ready: boolean; why?: string; needsBios?: boolean }

// ---- addresses ----

// A session's addresses come whole, as the browser would call them (/api/v1/...). The app's
// own client adds the server and /api itself, so this is the rest. Anything that isn't one of
// this server's API addresses is no address at all.
export function apiPath(url: string | undefined): string | null {
  if (!url || !url.startsWith('/api/') || url.includes('://') || url.includes('\\')) return null
  return url.slice('/api'.length)
}

// ---- forms drawn from a schema ----

export const same = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null)

// An emulator already installed on this server, which an administrator added by its path:
// crates/wittyplay-emulators/src/own.rs. Args holds {game}, {config}, {bios} and {settings}.
export type OwnProgram = { id?: string; name: string; systems: string[]; program: string; args?: string[]; configDir?: string; like?: string; added?: number }
