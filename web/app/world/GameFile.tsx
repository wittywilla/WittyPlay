// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Your game file: everything you have of one game in one file, to keep or to move. A file brought in is shown
// first; nothing changes until "Take in" is pressed.
import { useState } from 'react'
import { saveRoute } from '../host/download'
import { pickFile, type SettingsHost } from '../../settings'
import { Btn } from './kit'

type Seen = {
  title: string; made: number
  saves: { slot: number; name: string; at: number; will: 'new' | 'same' | 'moved' | 'no room' }[]
  battery: boolean; shots: number; cheats: number; settings: boolean; layout: boolean; seconds: number; warnings: string[]
}

const WILL = { new: 'new', same: 'already here', moved: 'goes into a free slot', 'no room': 'no free slot' }
const count = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`

export default function GameFile({ host, itemId, title, say, changed }: { host: SettingsHost; itemId: number; title: string; say: (t: string) => void; changed: () => void }) {
  const at = `/modules/wittyplay/games/${itemId}/mine`
  const [file, setFile] = useState<File | null>(null)
  const [seen, setSeen] = useState<Seen | null>(null)
  const [skip, setSkip] = useState<string[]>([])
  const [busy, setBusy] = useState(false)
  const words = (e: unknown) => (e instanceof Error && e.message) || 'That did not work. Try again.'
  const keep = async () => {
    try { if (await saveRoute(`${title} my-saves.wittyplay`, 'application/zip', `${at}/file`)) say('Your game file is saved') } catch (e) { say(words(e)) }
  }
  const bring = async () => {
    const f = await pickFile('.wittyplay')
    if (!f) return
    setBusy(true); setSeen(null); setSkip([])
    try { setSeen(await host.upload<Seen>('POST', `${at}/look`, f)); setFile(f) } catch (e) { say(words(e)) }
    setBusy(false)
  }
  const parts = seen ? [
    { id: 'saves', show: !!seen.saves.length, text: count(seen.saves.length, 'save'), more: seen.saves.map((s) => `${s.name || (s.slot ? `Slot ${s.slot}` : 'Where you stopped')}: ${WILL[s.will]}`).join('; ') },
    { id: 'battery', show: seen.battery, text: 'The game’s own memory', more: 'The one you have now is kept beside it' },
    { id: 'shots', show: !!seen.shots, text: count(seen.shots, 'picture'), more: '' },
    { id: 'settings', show: seen.settings, text: 'Settings for this game', more: 'Replaces yours' },
    { id: 'layout', show: seen.layout, text: 'Controller layout', more: 'Replaces yours for this console' },
    { id: 'cheats', show: !!seen.cheats, text: count(seen.cheats, 'cheat'), more: 'Replaces your list' },
    { id: 'time', show: !!seen.seconds, text: 'Play time and favorite', more: seen.seconds >= 60 ? `${count(Math.round(seen.seconds / 60), 'minute')} played` : '' },
  ].filter((p) => p.show) : []
  const take = async () => {
    if (!file) return
    setBusy(true)
    try {
      await host.upload('POST', `${at}/take?parts=${parts.map((p) => p.id).filter((id) => !skip.includes(id)).join(',')}`, file)
      say('Taken in'); setSeen(null); setFile(null); changed()
    } catch (e) { say(words(e)) }
    setBusy(false)
  }
  return (
    <div className="w-gamefile">
      <p className="w-soft">Your saves, pictures, settings, controller layout, cheats and play time in one file. The game itself is never in it.</p>
      <div className="w-row"><Btn id="gamefile-keep" onClick={keep}>Save a copy</Btn><Btn kind="quiet" disabled={busy} onClick={bring}>{busy ? 'Reading…' : 'Bring a file in'}</Btn></div>
      {seen && <section aria-label="What is in the file">
        <h3 dir="auto">In this file: {seen.title}</h3>
        {seen.warnings.map((t) => <p key={t} role="alert">{t}</p>)}
        {parts.length ? <ul>{parts.map((p) => (
          <li key={p.id}><label><input type="checkbox" checked={!skip.includes(p.id)} onChange={(e) => setSkip(e.target.checked ? skip.filter((x) => x !== p.id) : [...skip, p.id])} />
            <span><b>{p.text}</b>{p.more && <small dir="auto">{p.more}</small>}</span></label></li>
        ))}</ul> : <p className="w-soft">There is nothing in it to take in.</p>}
        <div className="w-row"><Btn kind="main" disabled={busy || parts.every((p) => skip.includes(p.id))} onClick={take}>Take in</Btn><Btn kind="quiet" onClick={() => { setSeen(null); setFile(null) }}>Cancel</Btn></div>
      </section>}
    </div>
  )
}
