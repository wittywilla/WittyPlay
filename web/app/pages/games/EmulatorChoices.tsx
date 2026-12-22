// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { lazy, Suspense, useEffect, useState } from 'react'
import type { Item } from '../../host/api'
import { openPlayer } from '../../shell/openPlayer'
import { emulatorsApi } from './emulatorsApi'
import type { GameEmulator } from './emulatorsLogic'
import './emulators.css'
import './choices.css'

// Most people never open these, so nobody downloads them until they do.
const EmulatorSettingsDialog = lazy(() => import('./EmulatorSettings'))

// On a game's page, under Play: the standalone emulators that could play this game, where the
// server has any. Each can start the game, or says why it can't right now, and has its own
// settings: someone's own for all their games, or for this one.
//
// Most servers have none, and then this is nothing at all: asked for once the page is up, and
// silent if the answer is empty or doesn't come.
export function EmulatorChoices({ it }: { it: Item }) {
  const [list, setList] = useState<GameEmulator[]>([])
  const [settings, setSettings] = useState<GameEmulator | null>(null)
  useEffect(() => {
    let live = true
    setList([])
    emulatorsApi.forGame(it.id).then((l) => { if (live) setList(Array.isArray(l) ? l : []) }).catch(() => {})
    return () => { live = false }
  }, [it.id])
  if (!list.length) return null
  return (
    <div className="gm-emus" role="group" aria-label="Other ways to play this game">
      <h2 className="sr-only">Other ways to play this game</h2>
      <ul className="wp-choices">
        {list.map((e) => (
          <li key={e.id} className="wp-choice">
            {e.ready
              ? <button type="button" className="wp-choice-main" onClick={() => { void openPlayer({ item: it.id, emulator: e.id }) }}><b>Play with {e.name}</b></button>
              : <span className="wp-choice-main"><b>Play with {e.name}</b>{e.why && <small>{e.why}</small>}</span>}
            {e.experimental && <span className="wp-choice-tag">Experimental</span>}
            <button type="button" className="btn ghost" aria-label={`${e.name} settings`} title="Emulator settings" onClick={() => setSettings(e)}>Settings</button>
          </li>
        ))}
      </ul>
      {settings && <Suspense fallback={null}><EmulatorSettingsDialog emulator={{ id: settings.id, name: settings.name }} game={{ id: it.id, title: it.title }} onClose={() => setSettings(null)} /></Suspense>}
    </div>
  )
}
