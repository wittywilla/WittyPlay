// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The code that brings a phone, or someone in another home, into the game being played: big enough to read
// from the sofa, with the two things to do on the phone.
import { useEffect, useState } from 'react'
import { useInputKind } from './prompts'

export function JoinCode({ get }: { get: () => Promise<{ code: string }> }) {
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const show = async () => {
    setBusy(true); setFailed(false)
    try { setCode((await get()).code) } catch { setFailed(true) } finally { setBusy(false) }
  }
  // With only a remote in hand, the code is there at once: nothing to hunt for.
  const remote = useInputKind().kind === 'remote'
  useEffect(() => { if (remote) void show() }, []) // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <section className={'wps-join' + (remote ? ' far' : '')} aria-label="Play from a phone">
      <h2>Play with your phone</h2>
      <ol>
        <li><span>On your phone, open Games and press <b>Join with a code</b>.</span></li>
        <li><span>Type this code.</span></li>
      </ol>
      {failed && <p role="alert">The code didn’t arrive. Try again.</p>}
      {code
        ? <output aria-label={`Code ${code.split('').join(' ')}`}>{code}<small>Good for 10 minutes</small></output>
        : <button type="button" className="wp-btn primary" disabled={busy} aria-busy={busy} onClick={() => void show()}>{busy ? 'One moment…' : 'Show a code'}</button>}
    </section>
  )
}
