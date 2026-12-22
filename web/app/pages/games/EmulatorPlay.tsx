// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { lazy, Suspense, useEffect, useMemo, useRef, useState, type ComponentType } from 'react'
import { api, ApiError, type Item } from '../../host/api'
import { Spinner } from '../../host/components/common'
import { reportClient } from '../../host/errorReport'
import { IconGamepad } from '../../host/icons'
import { EmptyState } from '../../host/ui/index'
import type { ControlsData } from '../../../consoles'
import type { EmulatorHost, EmulatorSession } from '../../../emulator'
import type { ControllerData } from '../../../mapping'
import type { SettingsView } from '../../../settings'
import { emulatorsApi, sessionHost } from './emulatorsApi'
import './emulators.css'

// A game played with a standalone emulator: the page that starts it and holds its player. The
// player is WittyPlay's, from the same bundle as the one for a core's game, loaded when a game
// is opened. The game's own page sends people here (EmulatorChoices), as /game/{id}?emulator=.

type PlayerProps = { host: EmulatorHost; session: EmulatorSession; title: string; onExit: () => void }

const Player = lazy(() => import('../../../EmulatorPlayer').then((m) => ({ default: m.EmulatorPlayer as ComponentType<PlayerProps> })))

// Starting a game takes a container, so one press starts one game: a page drawn twice (as React
// does while developing) shares the first request, and a game that arrives after its page has
// gone is stopped again rather than left running with nobody playing it.
const starting = new Map<string, { session: Promise<EmulatorSession>; wanted: number }>()
function start(itemId: number, emulator: string) {
  const key = `${itemId}:${emulator}`
  let s = starting.get(key)
  if (!s) {
    const made = { session: emulatorsApi.play(itemId, emulator), wanted: 0 }
    s = made
    starting.set(key, made)
    made.session.then((session) => {
      starting.delete(key)
      if (made.wanted <= 0) void sessionHost(session).stop().catch(() => {})
    }, () => { starting.delete(key) })
  }
  const mine = s
  mine.wanted++
  return { session: mine.session, release: () => { mine.wanted-- } }
}

export default function EmulatorPlay({ it, emulator, onClose }: { it: Item; emulator: string; onClose: () => void }) {
  const [session, setSession] = useState<EmulatorSession | null>(null)
  const [error, setError] = useState<{ text: string; again: boolean } | null>(null)
  const [attempt, setAttempt] = useState(0)
  // Gives the start up: Cancel does it at once, since the host may take a moment to take the page away.
  const giveUp = useRef(() => {})
  useEffect(() => {
    let live = true
    setError(null)
    const s = start(it.id, emulator)
    s.session.then((got) => { if (live) setSession(got) }, (e) => {
      if (!live) return
      // Busy is worth trying again in a while; anything else the server refused stays refused.
      const status = e instanceof ApiError ? e.status : 0
      setError({ text: e?.message || 'The server didn’t say why.', again: status === 503 || status === 0 || status >= 500 })
    })
    giveUp.current = () => { if (live) { live = false; s.release() } }
    return () => giveUp.current()
  }, [it.id, emulator, attempt])

  const host = useMemo<EmulatorHost | null>(() => session && sessionHost(session, {
    // The console's own controller, as for a core's game. The player has a usual one without it.
    controls: (device) => api.get<ControlsData>(`/modules/wittyplay/consoles/${encodeURIComponent(it.console || '')}/controls?device=${encodeURIComponent(device)}&game=${it.id}`),
    controllers: () => api.get<ControllerData>('/modules/wittyplay/game-controllers'),
    // The same volume and mute as in every other game.
    loudness: () => api.get<SettingsView>(`/modules/wittyplay/games/settings?item=${it.id}`).then(({ resolved: { values } }) => ({
      volume: typeof values['audio.volume'] === 'number' ? values['audio.volume'] : 1, muted: values['audio.mute'] === true,
    })),
    keepLoudness: async ({ volume, muted }) => { await api.put('/modules/wittyplay/games/settings', { level: 'person', settings: { 'audio.volume': volume, 'audio.mute': muted }, coreOptions: {} }) },
    report: (level, message) => reportClient({ level, kind: 'game', message, module: 'wittyplay' }),
  }), [session, it.id, it.console])

  if (error) {
    return (
      <div className="emu-start" role="alert">
        <EmptyState icon={<IconGamepad />} title={`${it.title} didn’t start`} text={error.text}
          action={<div className="emu-start-actions">
            {error.again && <button type="button" className="btn primary" onClick={() => setAttempt((n) => n + 1)}>Try again</button>}
            <button type="button" className={'btn' + (error.again ? '' : ' primary')} autoFocus={!error.again} onClick={onClose}>Back</button>
          </div>} />
      </div>
    )
  }
  if (!session || !host) {
    return (
      <div className="emu-start" role="status">
        <EmptyState icon={<IconGamepad />} title={`Starting ${it.title}…`} text="The emulator is starting on the server. The first start can take a little while."
          action={<button type="button" className="btn" onClick={() => { giveUp.current(); onClose() }}>Cancel</button>} />
      </div>
    )
  }
  return <Suspense fallback={<Spinner />}><Player host={host} session={session} title={it.title} onExit={onClose} /></Suspense>
}
