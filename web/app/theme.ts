// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The look the app gives the page: its mode, and its design tokens as variables the stylesheet
// reads (--wk-bg, --wk-fg, ...), over the stylesheet's own colours for when it gives none.
export type Theme = { mode: 'light' | 'dark'; tokens: Record<string, string | number> }

export function applyTheme(t: Partial<Theme> | undefined, root: HTMLElement = document.documentElement) {
  if (!t) return
  if (t.mode) root.dataset.mode = t.mode
  for (const [k, v] of Object.entries(t.tokens ?? {})) {
    if (/^[a-zA-Z][\w-]*$/.test(k)) root.style.setProperty(`--wk-${k}`, String(v))
  }
}
