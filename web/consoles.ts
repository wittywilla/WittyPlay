// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import type { KeyMap, PadMap, Profile, ProfileOptions } from './mapping'

// A console's controller comes from the server as data, so a TV app and this player
// read the same thing (GET /api/v2/modules/wittyplay/consoles/{console}/controls). Only
// the RetroPad's button numbers are written down here.

export const SELECT = 2, START = 3, UP = 4, DOWN = 5, LEFT = 6, RIGHT = 7

export type Control = { key: string; id: number; label: string; kind: 'dpad' | 'stick' | 'face' | 'shoulder' | 'meta'; stick?: boolean }
export type Target = { id: number; label: string; group: 'dpad' | 'face' | 'shoulder' | 'meta' | 'stick' }
export type { KeyMap, PadMap }
export type Placement = { x: number; y: number; size: number; opacity: number; hidden?: boolean }
export type Layout = Record<string, Placement>
export type Orientation = 'landscape' | 'portrait'
/** The shapes of screen a layout is kept for. */
export type Shape = 'phone-portrait' | 'phone-landscape' | 'tablet-portrait' | 'tablet-landscape' | 'desktop' | 'tv'
export type Spot = { x: number; y: number }
/** A person's arrangement for one shape of screen; `screens` is an app's own, and is kept as it is. */
export type SavedLayout = { controls?: Layout; menu?: Spot; touchbar?: Spot; screens?: unknown[]; faceTogether?: boolean; screensTogether?: boolean }
export type Background = { version: number; fit: 'cover' | 'contain'; x: number; y: number; dim: number }
// pointer: the console has a touch screen, or (aim) a pointer aimed as a Wii Remote is, whose press is also aimPress
export type PadShape = { art: string; sticks?: boolean; stickFirst?: boolean; pointer?: boolean; aim?: boolean; aimPress?: number }

export type ControlsData = {
  console: string
  pad: PadShape
  controls: Control[]
  targets: Target[]
  defaults: { gamepad: PadMap; keyboard: KeyMap; remote: KeyMap; touch: Record<Orientation, Layout>; options: ProfileOptions }
  saved: { keyboard: KeyMap | null; layouts: Partial<Record<Shape, SavedLayout>> }
  game: number
  profiles: Profile[]
  background: Background
}

export type SaveControl = { kind: 'keyboard' | 'layout'; key?: Shape; data: KeyMap | SavedLayout | null }

