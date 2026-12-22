// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useState } from 'react'
import type { NavItem } from './navModel'

/** Whether a media query holds, and follows it. */
export function useMedia(query: string) {
  const [on, setOn] = useState(() => window.matchMedia(query).matches)
  useEffect(() => {
    const mq = window.matchMedia(query)
    const change = () => setOn(mq.matches)
    change()
    mq.addEventListener('change', change)
    return () => mq.removeEventListener('change', change)
  }, [query])
  return on
}

export type MenuState = { server: boolean; all: NavItem[]; rows: { id: string; title: string; hidden: boolean; fixed: boolean; item?: NavItem }[] }

/**
 * The app's menu. A view doesn't see the host's menu, so this is always empty and `server` is false: whatever asked "is WittyPlay in
 * the menu" (the old Games redirect) gets "no", and a view that needs the answer asks the host (witty.navigate).
 */
export function useMenu(): MenuState {
  return { server: false, all: [], rows: [] }
}
