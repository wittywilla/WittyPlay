// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game that runs too slowly on this computer offers lighter settings, once for each console.
import { useEffect, useState } from 'react'
import { forDevice, getUserPref, setUserPref } from './app/host/ui/userPrefs'

type Request = <T>(method: string, path: string, body?: unknown) => Promise<T>

const TOO_SLOW = 0.92
const LIGHTER = { 'emulation.rewind': false, 'emulation.runAheadAuto': false, 'emulation.runAhead': 0, 'emulation.frameSkip': 'auto' }

export default function LighterOffer({ request, sid, console: id, say }: { request: Request; sid: string; console: string; say: (t: string) => void }) {
  const key = forDevice(`player.lighterOffered.${id}`)
  const [offer, setOffer] = useState(false)
  useEffect(() => {
    if (getUserPref(key, false)) return
    let slow = 0
    const t = window.setInterval(() => void request<{ share?: number }>('GET', `/modules/wittyplay/play/${encodeURIComponent(sid)}/stats`).then((s) => {
      // Three looks in a row, so that one hitch is not taken for a slow computer.
      slow = s.share !== undefined && s.share < TOO_SLOW ? slow + 1 : 0
      if (slow >= 3) { window.clearInterval(t); setOffer(true); void setUserPref(key, true) }
    }, () => {}), 7000)
    return () => window.clearInterval(t)
  }, [key, request, sid])
  if (!offer) return null
  const use = () => {
    setOffer(false)
    void request('PUT', '/modules/wittyplay/games/settings', { level: 'console', console: id, settings: LIGHTER }).then(
      () => say('Lighter settings are on for this console'),
      (e) => say(e?.message || 'The settings could not be changed'),
    )
  }
  return (
    <div className="wp-lighter" role="alertdialog" aria-label="This game is running slowly">
      <p>This game is running slowly here. Lighter settings turn off extras that cost speed.</p>
      <button type="button" className="wp-btn primary" autoFocus onClick={use}>Use lighter settings</button>
      <button type="button" className="wp-btn" onClick={() => setOffer(false)}>Not now</button>
    </div>
  )
}
