// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useSyncExternalStore } from 'react'

// TV mode: the view laid out and driven like the TV apps. It is on when the host says the view is on a TV (hello.device);
// ?tv=1 or ?tv=0 in the view's address says otherwise.
const listeners = new Set<() => void>()
const asked = new URLSearchParams(location.search).get('tv')
let on = asked === '1'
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
/** What the host says of the device, unless the address asked for one or the other. */
export function setTvMode(tv: boolean) {
  apply(asked === '1' || asked === '0' ? asked === '1' : tv)
}
export const useTvMode = (): boolean => useSyncExternalStore((l) => { listeners.add(l); return () => { listeners.delete(l) } }, getTvMode)
