// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game as something a remote steers (stop, pause and play it from a phone, a headset or the lock screen): the host
// asks the view with `control` and waits for its answer (witty.js).
import { useEffect, useRef } from 'react'
import { host } from '../../bridge'

export type RemoteAsk = 'stop' | 'pause' | 'play'

/** `handle` answers true when it did what was asked. */
export function useGameRemote(handle: (ask: RemoteAsk) => boolean | Promise<boolean>): void {
  const latest = useRef(handle)
  latest.current = handle
  useEffect(() => {
    let off: (() => void) | undefined
    try {
      off = host().on('control', ({ action }: { action?: string }) => (action === 'stop' || action === 'pause' || action === 'play' ? latest.current(action) : false))
    } catch { return } // no host: nothing can ask
    return () => off?.()
  }, [])
}
