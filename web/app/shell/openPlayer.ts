// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Opens the player view for a game, from any other view: a plain start plays the item (witty.play, the host's own player
// choice, which is this module's player view for a game); a start with options (resume, a save, safe mode, a standalone
// emulator, a seat) opens the view with them as its hello params.
import { host } from '../bridge'
import { startQuery, type PlayStart } from './playPaths'

export function openPlayer(s: PlayStart): Promise<unknown> {
  const q = startQuery(s)
  if (![...q.keys()].length) return host().play({ item: String(s.item) })
  return host().navigate({ view: 'player', params: { ...Object.fromEntries(q), item: String(s.item) } })
}
