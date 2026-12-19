// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game as something another device steers (stop it from a phone). The device list and the remote's commands are the host's:
// the view bridge has no message for "a remote asked this game to stop" yet, so this does nothing until it does. The game's own
// controls (the Home button, Escape) are unaffected. docs/port/web-kit.md lists it for the lead.
export function useGameRemote(_itemId: number, _close: () => void): void {
  void _itemId; void _close
}
