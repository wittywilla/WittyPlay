// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The code that brings a phone, or someone in another home, into the game being played.
import { useState } from 'react'

export function JoinCode({ get }: { get: () => Promise<{ code: string }> }) {
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const show = async () => {
    setBusy(true); setFailed(false)
    try { setCode((await get()).code) } catch { setFailed(true) } finally { setBusy(false) }
  }
  return (
    <section className="wps-join" aria-label="Play from a phone">
      <div>
        <h2>Use your phone as a controller</h2>
        <p>On the phone, open Games, then Together, and type the code. Signed in as you, it plays as player 1. Someone else signed in here takes the next seat.</p>
        {failed && <p role="alert">The code didn’t arrive. Try again.</p>}
      </div>
      {code
        ? <output aria-label={`Code ${code.split('').join(' ')}`}>{code}<small>Good for 10 minutes</small></output>
        : <button type="button" className="wp-btn primary" disabled={busy} aria-busy={busy} onClick={() => void show()}>{busy ? 'One moment…' : 'Show a code'}</button>}
    </section>
  )
}
