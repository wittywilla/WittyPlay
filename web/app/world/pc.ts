// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The games on the gaming PCs a person may play, shaped like every other game, so they stand in the same rows, grids
// and pages. They come from the modules that stream them (WittyRigs, WittyCouch), and are played by their pages.
import { useMemo } from 'react'
import { host } from '../bridge'
import { toast } from '../host/state'
import { getUserPref, setUserPref, useUserPref } from '../host/ui/userPrefs'
import { useBinaryUrl, useItemImage } from '../pictures'
import { M, useAsk, type Game } from './kit'

export type PcGame = { key: string; source: 'shared' | 'own'; id: string; title: string; pc: string; state: string; running: boolean; cover?: string; page: string; params: Record<string, string> }
type Answer = { games: Omit<PcGame, 'key'>[]; pcs: number; have?: string[] }
const PLAYED = 'worldPcPlayed'
const LIKED = 'worldPcFavorites'

/** A PC game as a game of the world. Its number is below zero, so it is never one of the library's. */
const asGame = (g: PcGame, n: number, played: Record<string, number>, liked: string[]): Game =>
  ({ id: -1 - n, pc: g, title: g.title, sortTitle: g.title, console: 'pc', year: null, genres: [], favourite: liked.includes(g.key), lastPlayed: played[g.key] ?? 0 }) as unknown as Game

export function usePcGames() {
  const { data, error, retry } = useAsk<Answer>('/games/pc')
  const [played] = useUserPref<Record<string, number>>(PLAYED, {})
  const [liked] = useUserPref<string[]>(LIKED, [])
  const games = useMemo(() => (data?.games ?? []).map((g, n) => asGame({ ...g, key: `${g.source}:${g.id}` }, n, played, liked)), [data, played, liked])
  // An answer that never came is the same as no PC: the world carries on without them.
  return { games, have: data?.have ?? [], waiting: !data && !error, retry }
}

/** Puts a PC game among this person's favorites, or takes it out. They are this person's choice, like the library's. */
export function likePc(key: string, on: boolean) {
  const rest = getUserPref<string[]>(LIKED, []).filter((k) => k !== key)
  void setUserPref(LIKED, on ? [key, ...rest].slice(0, 200) : rest)
}

/** Opens a PC game in its module's own player, and remembers it as played. */
export function playPc(g: PcGame) {
  const played = { ...getUserPref<Record<string, number>>(PLAYED, {}), [g.key]: Math.floor(Date.now() / 1000) }
  void setUserPref(PLAYED, Object.fromEntries(Object.entries(played).sort((a, b) => b[1] - a[1]).slice(0, 40)))
  void host().navigate({ page: g.page, params: g.params }).catch(() => toast('That game could not be opened here.'))
}

/** A PC game's picture: a shared PC's game has one in the library, a person's own is kept by WittyCouch. */
export function usePcCover(g: PcGame | undefined, width = 480) {
  const shared = useItemImage(g?.source === 'shared' ? g.cover : null, 'poster', width)
  const own = useBinaryUrl(g?.source === 'own' && g.cover ? `${M}/games/pc/art/${encodeURIComponent(g.cover)}` : null)
  return shared || own
}

/** By name, as the library's games are ordered. */
export const byTitle = (a: Game, b: Game) => (a.sortTitle || a.title).localeCompare(b.sortTitle || b.title, undefined, { sensitivity: 'base', numeric: true })
