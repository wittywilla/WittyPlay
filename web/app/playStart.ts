// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What opens the player view (its hello params): which game, and how to start it (playStart.test.mjs).

/** What the player view is told when it opens: the game, and how to start it (witty.json view `player`, its hello params). */
export type PlayStart = { item: number; resume?: boolean; slot?: number; safe?: boolean; emulator?: string; join?: string; invite?: string; pad?: boolean }

/** The start of the player from a view's hello params: `item` is a game's id (a number or its digits); the rest are optional. */
export function startOf(params: Record<string, unknown> | undefined): PlayStart | null {
  const p = params || {}
  const item = Number(p.item)
  if (!Number.isInteger(item) || item <= 0) return null
  const flag = (v: unknown) => v === true || v === 1 || v === '1' || v === 'true'
  const word = (v: unknown) => (typeof v === 'string' && /^[A-Za-z0-9_.-]{1,64}$/.test(v) ? v : undefined)
  const slot = Number(p.slot)
  return {
    item,
    ...(flag(p.resume) && { resume: true }),
    ...(Number.isInteger(slot) && slot > 0 && { slot }),
    ...(flag(p.safe) && { safe: true }),
    ...(word(p.emulator) && { emulator: word(p.emulator) }),
    ...(word(p.join) && { join: word(p.join) }),
    ...(word(p.invite) && { invite: word(p.invite) }),
    ...(flag(p.pad) && { pad: true }),
  }
}

/** The same start as a query (?resume=1&slot=3), which joinedGame reads. */
export const startQuery = (s: PlayStart): URLSearchParams => {
  const q = new URLSearchParams()
  if (s.resume) q.set('resume', '1')
  if (s.slot) q.set('slot', String(s.slot))
  if (s.safe) q.set('safe', '1')
  if (s.emulator) q.set('emulator', s.emulator)
  if (s.join) q.set('join', s.join)
  if (s.invite) q.set('invite', s.invite)
  if (s.pad) q.set('pad', '1')
  return q
}
