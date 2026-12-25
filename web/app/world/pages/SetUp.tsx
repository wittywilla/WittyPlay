// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The big card while no game can be played yet: it is the way there. The administrator gets the players for every
// console in one go, each licence shown first; everyone else can ask them to.
import { useEffect, useState } from 'react'
import { api } from '../../api'
import { getConsoles } from '../../pages/games/consoles'
import { Dialog } from '../../host/ui/Overlay'
import type { GameConsole } from '../../gameTypes'
import { ConsoleArt, Shell } from '../art'
import { Icon } from '../icons'
import { Btn, count, forget, M, stateOf, useAsk, usePicture, useWorld, type Game } from '../kit'
import { offerOf } from './Consoles'

export function SetUp({ g, consoles }: { g?: Game; consoles: GameConsole[] }) {
  const w = useWorld()
  const con = g && w.consoleOf(g.console)
  const [cover] = usePicture(g?.id, 'poster', 640)
  const who = useAsk<{ admin: string; sizes?: Record<string, number> }>('/games/setup')
  const needs = consoles.filter((c) => stateOf(c).need === 'core' && offerOf(c))
  const [open, setOpen] = useState(false)
  const [at, setAt] = useState('')
  const [failed, setFailed] = useState('')
  const [asked, setAsked] = useState(false)
  const [reading, setReading] = useState<GameConsole | null>(null)
  const [text, setText] = useState('')
  const read = reading ? offerOf(reading) : undefined
  useEffect(() => {
    setText('')
    if (read) void import('../licences').then((m) => setText(m.licenceText(read.license) || 'This player has terms of its own. Its makers publish them with its source code.'))
  }, [read?.id]) // eslint-disable-line react-hooks/exhaustive-deps
  // What the downloads take on this server, told only when it is known for every one of them.
  const sizes = needs.map((c) => who.data?.sizes?.[offerOf(c)!.id] ?? 0)
  const total = sizes.every((n) => n > 0) ? [...new Map(needs.map((c, i) => [offerOf(c)!.id, sizes[i]])).values()].reduce((a, b) => a + b, 0) : 0
  const about = total ? `about ${Math.max(1, Math.round(total / 1e6 / 5) * 5)} MB` : ''
  const run = async () => {
    setOpen(false); setFailed('')
    const not: string[] = []
    let why = ''
    for (const c of needs) { setAt(c.name); try { await api.post(`${M}/gaming/cores/${offerOf(c)!.id}/install`) } catch (e) { not.push(c.short); why = (e as Error)?.message || why } }
    setAt('')
    await getConsoles(true).catch(() => {})
    forget('/games/')
    if (not.length) setFailed(`Not set up: ${not.join(', ')}. ${why}`)
    else w.say('Ready to play')
  }
  const ask = async () => {
    try { await api.post(`${M}/games/setup/ask`); setAsked(true) } catch { w.say('The note could not be sent. Try again.') }
  }
  const name = who.data?.admin || `the person who runs ${w.server || 'this server'}`
  return (
    <section className="w-hero" aria-label="Set up games" data-block>
      {g && <div className="w-hero-cover"><Shell console={g.console || ''} media={con?.media} style={w.look.pictures} mark={g.title} src={cover} short={con?.short ?? ''} tilt /></div>}
      <div className="w-hero-words">
        <p className="w-eyebrow">{w.admin ? 'One step before the first game' : 'Nearly there'}</p>
        <h1>{w.admin ? (needs.length ? `Get the free players for your ${count(needs.length, 'console')}` : 'Finish setting up your consoles') : `Ask ${name} to set up games`}</h1>
        <p className="w-hero-text w-setup" aria-live="polite">{at ? `Setting up ${at}…` : failed || (w.admin
          ? (needs.length ? `A player is the small program that runs one console’s games. ${about ? `Together they take ${about}. ` : ''}You see each license first.` : 'Your consoles need something this page can’t download for you. See what each one is missing.')
          : asked ? `Sent. ${who.data?.admin || 'They'} will see it in the server’s notifications.` : 'The games are here, but no console can play them yet.')}</p>
        <div className="w-acts">
          {w.admin
            ? (needs.length
              ? <Btn kind="main" big first id="continue" icon="download" busy={!!at} onClick={() => setOpen(true)}>{failed ? 'Try again' : needs.length === 1 ? `Set up ${needs[0].short}` : `Set up all ${needs.length}`}</Btn>
              : <Btn kind="main" big first id="continue" icon="settings" onClick={() => { w.section({ at: 'settings' }); w.go({ at: 'admin' }) }}>See what is missing</Btn>)
            : <Btn kind="main" big first id="continue" icon={asked ? 'check' : 'together'} disabled={asked} onClick={() => void ask()}>{asked ? 'Note sent' : 'Send them a note'}</Btn>}
          <Btn big id="hero-all" onClick={() => w.section({ at: 'games' })}>See the games</Btn>
        </div>
      </div>
      {con && <div className="w-hero-screen"><ConsoleArt c={con} /></div>}
      {open && !reading && <Dialog title="Before you download" size="wide" onClose={() => setOpen(false)} actions={<><Btn kind="main" first icon="download" onClick={() => void run()}>Download</Btn><Btn onClick={() => setOpen(false)}>Not now</Btn></>}>
        <p>{`These are their makers’ own work and come straight from the libretro project, once${about ? `. Together they take ${about}` : ''}. You download them for your own use, and play only games of your own. Press one to read its license.`}</p>
        <ul className="w-licences">{needs.map((c) => { const o = offerOf(c)!; return <li key={c.id}><button type="button" data-key={'lic' + c.id} onClick={() => setReading(c)}><Icon name="chip" /><b>{c.name}</b><span>{o.terms ? `${o.name}, made by ${o.terms.madeBy}` : o.name}</span>{o.terms?.forbids && <small>{o.terms.forbids}</small>}<em>{o.license || 'License not stated'}</em></button></li> })}</ul>
      </Dialog>}
      {open && reading && read && <Dialog title={`${read.name}: ${read.license || 'license not stated'}`} size="wide" onClose={() => setReading(null)} actions={<Btn kind="main" first onClick={() => setReading(null)}>Back to the list</Btn>}>
        <pre className="w-licence-text" tabIndex={0}>{text}</pre>
      </Dialog>}
    </section>
  )
}
