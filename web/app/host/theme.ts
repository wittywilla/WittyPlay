// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the pages took from the server's theme.ts: WittyPlay's full-screen mode takes over the palette. A view's look is the
// host's theme tokens (--wk-*, ../theme.ts); this only marks the page, so the stylesheet of the game screen can tell.
let playMode = false
export function setPlayMode(on: boolean) {
  if (on === playMode) return
  playMode = on
  document.documentElement.classList.toggle('play-mode', on)
}
export const inPlayMode = () => playMode
