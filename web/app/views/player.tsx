// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The player view: one game, full window. What opened it comes in the hello's params ({ item, resume, slot, safe, emulator,
// join, invite }: playStart.ts startOf); closing the game goes to the game's own page in the app.
import { boot } from '../boot'
import { GamePage } from '../pages/Games'
import { startOf } from '../playStart'
import { useNav } from '../world/nav'

/** Controllers, arrows and a remote move about the player's own menus and notices, as they do in the world. */
function Steered({ start }: { start: NonNullable<ReturnType<typeof startOf>> }) {
  useNav(() => {}, () => {})
  return <GamePage start={start} />
}

void boot('/', (hello) => {
  const start = startOf(hello.params)
  if (!start) return <div className="wp-empty" role="alert"><h2>No game to play</h2><p className="muted">This page is opened with a game to play.</p></div>
  return <Steered start={start} />
})
