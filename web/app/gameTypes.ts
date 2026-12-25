// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What WittyPlay's own routes answer (module API 5): game details, the review of a games library,
// metadata sources, consoles and cores. Each is called at /modules/wittyplay/<path> through the
// app's api. The app's item types (Item, Library) stay the app's.
import type { CoreSupport } from './pages/games/platforms'

/** What a person reads before a core is downloaded: `text` is all of it, the rest are its parts. */
export type Terms = { madeBy: string; source: string; license: string; forbids?: string; text: string }

export type GameMetaStatus = {
  running: boolean; phase: string; total: number; pending: number; matched: number; byChecksum: number; pictures: number; withPoster: number; withDetails: number
  consoles: Record<string, { total: number; matched: number; byChecksum: number }>; paused: { source: string; until: number; why: string }[]; keysSet: boolean
}
export type GameSource = {
  id: string; name: string; site: string; why: string; gives: string[]; fields: { setting: string; label: string; hint?: string }[]; keyUrl?: string; cost: string; steps?: string[]
  limit: string; sends: string; credit: string; license: string; unavailable?: string; on: boolean; ready: boolean; saved: string[]; used?: number; allowance?: number; period?: string
}
export type GameCore = { id: string; name: string; license: string; source?: string; sha256?: string; nonCommercial?: boolean; licenseSource?: string; version?: string; unapproved?: boolean }
export type GameConsole = {
  id: string; name: string; short: string; also?: string[]; extensions: string[]; cores: GameCore[]; bios?: { file: string; for: string; required: boolean }[]
  unavailable?: string; installed: GameCore[]; ready: boolean; count?: number; needsGpu?: boolean
  // When it isn't ready: why (gpu means this server can't draw its games), in words for people.
  reason?: 'unavailable' | 'core' | 'gpu' | 'emulator'; message?: string; gpuMissing?: string
  // Standalone emulators set up to play it here, and the one Play starts when no core plays it.
  standaloneEmulators?: { id: string; name: string; version: string; ready: boolean; why?: string }[]; standalone?: string
  // How fast its games can be expected to run on this server, and what the server chose for it.
  speed?: { verdict: 'runs-well' | 'needs-lighter' | 'may-be-slow' | 'not-measured'; title: string; text: string }
  totalGames?: number
  // The games library its games open in (the one kept for it, else the one with the most of them): see libraryFor.
  library?: number
  // Ready, with the processor drawing its games: no graphics card here. notice is the speed caveat.
  software?: boolean; notice?: string
  // Why the processor draws (no-card: none here; card-fault: its core draws wrongly on this system's card),
  // the core Play starts its games on unless a game has its own, and the BIOS file that core lacks.
  softwareWhy?: 'no-card' | 'card-fault'; playsOn?: string; biosMissing?: string
  // Where each core on offer runs, how it draws there, and here: see pages/games/platforms.tsx.
  coreSupport?: Record<string, CoreSupport>
  // What each core on offer is good at beside the console's others.
  coreAbout?: Record<string, { strength?: 'accuracy' | 'speed' | 'balanced'; about: string; terms?: Terms }>
  customCores?: GameCore[]; defaultCore?: string; shared?: string[]; padLike?: string; logoName?: string
  pad: { face: { id: number; label: string }[]; shoulder?: { id: number; label: string }[]; meta: { id: number; label: string }[]; sticks?: boolean; pointer?: boolean; art?: string }
  // Its era and years, how its games come, and what it can do.
  era?: 'first' | '8-bit' | '16-bit' | 'early-3d' | 'disc' | 'pocket'; launched?: number; ended?: number; media?: 'cart' | 'pocket' | 'disc'
  capabilities?: GameCapabilities
  // How its games stand on a shelf: its case and its cartridge or disc, as shapes to draw around a cover.
  shelf?: { case: GameShelfShape; cart: GameShelfShape }
}
export type GameShelfShape = { kind: string; aspect: number; height: number }
export type GameCapabilities = {
  screens: { count: number; touch?: number; layouts?: string[]; options?: Record<string, { layout: string; values: Record<string, [string, string]>; swap?: string; swapValues?: [string, string] }> }
  input: { ports: number; multitap?: number; sticks?: number; analogTriggers?: boolean; touch?: boolean; lightGun?: boolean; mouse?: boolean; motion?: boolean; keyboard?: boolean; mic?: boolean }
  media: { discs?: boolean; memoryCards?: number; bios: 'none' | 'optional' | 'required'; region?: Record<string, string> }
  play: { rumble?: boolean; rewindByDefault?: boolean }
  picture: { aspect: string; integer?: boolean; look: string }
}
