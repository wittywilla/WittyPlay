// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
export type PlayOnSource = { kind: 'item'; itemId: number; itemKind?: string; title?: string } | undefined

/**
 * "Play on another device": the host has the devices, and the view bridge has no message that opens its chooser yet, so a view
 * says so on the console. A page that offers it (the game's menu) can hide the entry until the bridge has it.
 */
export const openPlayOn = (source?: PlayOnSource | { [k: string]: unknown }): void => {
  console.warn('Play on another device needs a host feature the view bridge does not have yet.', source)
}
