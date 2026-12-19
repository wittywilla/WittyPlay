// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useSyncExternalStore } from 'react'

// TV mode: the view laid out and driven like the TV apps. It is on when the view's address says ?tv=1 (the host passes its
// own on), off with ?tv=0, else as this device last chose (setTvMode).
const KEY = 'wittyplay.tvmode'
const listeners = new Set<() => void>()
const initial = () => {
  const asked = new URLSearchParams(location.search).get('tv')
  if (asked === '1' || asked === '0') return asked === '1'
  try { return localStorage.getItem(KEY) === '1' } catch { return false }
}
let on = initial()
const apply = (next: boolean) => {
  on = next
  const html = document.documentElement
  html.classList.toggle('tv-mode', next)
  html.classList.toggle('ten-foot', next)
  html.classList.toggle('using-controller', next)
  listeners.forEach((l) => l())
}
apply(on)

export const getTvMode = () => on
export function setTvMode(next: boolean) {
  try { localStorage.setItem(KEY, next ? '1' : '0') } catch { /* for this visit only */ }
  apply(next)
}
export const useTvMode = (): boolean => useSyncExternalStore((l) => { listeners.add(l); return () => { listeners.delete(l) } }, getTvMode)
