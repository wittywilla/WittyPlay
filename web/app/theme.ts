// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The look the app gives the page. Its tokens (--surface, --text, --accent ...) are set on :root by the view bridge
// (witty.js applyTokens) and read by host/base.css; what is left here is the mode, light or dark.
export type Theme = { mode: 'light' | 'dark'; tokens: Record<string, string | number> }

export function applyTheme(t: Partial<Theme> | undefined, root: HTMLElement = document.documentElement) {
  if (t?.mode) root.dataset.mode = t.mode
}
