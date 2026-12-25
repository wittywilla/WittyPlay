// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The game stops when a controller it was being played with runs out or drops out, and says which one. It carries on
// by itself when that controller comes back, or another is picked up, and can be handed on or done without.
import { useEffect, useRef } from 'react'
import type { LostPad } from './input'
import { lostWords } from './words'

type Props = {
  lost: (LostPad & { battery?: number })[]
  others: { index: number; name: string; port: number }[] // controllers still here, which may take over
  onUse: (index: number, port: number) => void
  onWithout: () => void
  onMenu: () => void
}

export function LostPadNotice({ lost, others, onUse, onWithout, onMenu }: Props) {
  const box = useRef<HTMLDivElement>(null)
  // The focus is on the words, not on a button: whoever is still pressing buttons in the game chooses nothing by it.
  useEffect(() => { box.current?.focus({ preventScroll: true }) }, [])
  const first = lost[0]
  return (
    <div className="wp-lost">
      <div ref={box} className="wp-lost-card" role="alertdialog" aria-modal="true" aria-labelledby="wp-lost-title" aria-describedby="wp-lost-what" tabIndex={-1} data-first>
        <h2 id="wp-lost-title">Game paused</h2>
        <div id="wp-lost-what">
          {lost.map((p) => <p key={p.port}>{lostWords(p.port, p.name, p.battery)}</p>)}
          <p className="wp-muted">Turn it on or plug it in and press any button on it, or pick up another controller and press a button to take over. The game then carries on.</p>
        </div>
        <div className="wp-lost-actions">
          {others.map((o) => <button key={o.index} type="button" className="wp-btn" onClick={() => onUse(o.index, first.port)}>Give Player {first.port + 1} to {o.name} (now Player {o.port + 1})</button>)}
          <button type="button" className="wp-btn primary" onClick={onWithout}>Play on without it</button>
          <button type="button" className="wp-btn" onClick={onMenu}>Game menu</button>
        </div>
      </div>
    </div>
  )
}
