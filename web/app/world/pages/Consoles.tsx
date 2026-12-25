// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The consoles, each a drawn machine with its games and one plain state; and one console's own page.
import { useEffect, useState } from 'react'
import type { GameConsole, Terms } from '../../gameTypes'
import { ask as askFirst } from '../../host/ui/Overlay'
import { api } from '../../api'
import { getConsoles } from '../../pages/games/consoles'
import { host } from '../../bridge'
import { ConsoleArt, colours } from '../art'
import { Icon } from '../icons'
import { Btn, ConsoleTile, count, Empty, Failed, forget, Head, M, signOf, stateOf, useWorld, Wait, years } from '../kit'
import { Shelves } from './Games'

type Offer = { id: string; name: string; license: string; size?: number; about?: string; terms?: Terms }
export const offerOf = (c: GameConsole): Offer | undefined => {
  const can = c.cores.filter((k) => c.coreSupport?.[k.id]?.here.build !== false && c.coreSupport?.[k.id]?.here.draws !== 'none')
  const k = can.find((x) => x.id === (c.playsOn || c.defaultCore)) ?? can.find((x) => c.coreAbout?.[x.id]?.strength === 'balanced') ?? can[0]
  return k && { id: k.id, name: k.name, license: k.license, about: c.coreAbout?.[k.id]?.about, terms: c.coreAbout?.[k.id]?.terms }
}

/** Asks before a download, with who makes it, its license and what that forbids. Several are named together. */
export function agree(offers: Offer[]): Promise<boolean> {
  const [one] = offers
  const body = offers.length === 1
    ? one.terms?.text ?? `License: ${one.license || 'not stated'}. You download it for your own use.`
    : `${offers.map((o) => `${o.name} (${o.license || 'license not stated'})`).join(', ')}. ${offers.map((o) => o.terms?.forbids && `${o.name}: ${o.terms.forbids}`).filter(Boolean).join(' ')} Their makers’ own work, straight from the libretro project. You download them for your own use. No games come with them: play only games of your own.`
  return askFirst({ title: offers.length === 1 ? `Download ${one.name}?` : `Download ${offers.length} players?`, body, confirm: 'Download', cancel: 'Not now' })
}

/** What stands between a console and its games, said plainly, with the one button that puts it right. */
export function Fix({ c, onFixed, first, brief }: { c: GameConsole; onFixed: () => void; first?: boolean; brief?: boolean }) {
  const w = useWorld()
  const s = stateOf(c)
  const [at, setAt] = useState<{ received: number; total: number } | null>(null)
  const [failed, setFailed] = useState('')
  const [detail, setDetail] = useState(false)
  const offer = offerOf(c)
  if (s.tone === 'ok') return null
  const install = async () => {
    if (!offer || !(await agree([offer]))) return
    setFailed(''); setAt({ received: 0, total: 0 })
    const watch = window.setInterval(() => { void api.get<{ installing: boolean; received: number; total: number }>(`${M}/gaming/cores/${offer.id}/install`).then((p) => { if (p.installing) setAt(p) }, () => {}) }, 700)
    try { await api.post(`${M}/gaming/cores/${offer.id}/install`); await getConsoles(true); forget(); w.say(`${c.short} is ready`); onFixed() }
    catch (e) {
      const m = e instanceof Error ? e.message : ''
      setFailed(m || 'It could not be installed. Look if the server reaches the internet, and try again.')
    } finally { window.clearInterval(watch); setAt(null) }
  }
  const files = c.biosMissing ? [c.biosMissing] : (c.bios ?? []).filter((b) => b.required).map((b) => b.file)
  const words = s.need === 'core' ? (w.admin ? (offer ? `${c.name} needs one small download before its games can play.` : 'Nothing that plays its games is made for this server’s system.') : `Ask the person who runs ${w.server || 'this server'} to set it up. It takes them one press.`)
    : s.need === 'bios' ? `Its games need a file from the console itself${files.length ? `: ${files.join(', ')}` : ''}. ${w.admin ? 'WittyPlay can’t give it to you: copy it from a console of your own, and put it in the BIOS folder.' : `Ask the person who runs ${w.server || 'this server'} to add it.`}`
      : s.need === 'emulator' ? (w.admin ? 'Its games play in a separate emulator, which is set up by itself.' : `Ask the person who runs ${w.server || 'this server'} to set it up.`)
        : s.need === 'gpu' ? 'Its games are drawn by a graphics card, and this server has none that can be used.' : c.message || 'It can’t be played on this server.'
  const pct = at?.total ? Math.round((at.received / at.total) * 100) : 0
  return (
    <section className={'w-fix' + (brief && !failed && s.need === 'core' ? ' brief' : '')} aria-live="polite">
      <Icon name={failed ? 'warn' : signOf(s)} />
      <div><b>{failed ? 'That didn’t work' : s.need === 'core' ? (w.admin && !offer ? 'Not on this server' : 'Almost ready') : s.need === 'bios' ? 'One file is missing' : s.word}</b><p>{failed || words}{w.admin && s.need === 'core' && offer && !detail && <> <button type="button" className="w-link" data-key="fix-detail" onClick={() => setDetail(true)}>What is downloaded?</button></>}</p>{detail && offer && <p>{`${offer.name}, the program that plays these games.${offer.about ? ' ' + offer.about.replace(/\.?$/, '.') : ''} It comes from the libretro download server, under the ${offer.license} license.`}</p>}{at && <div className="w-bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100} aria-label="Installing"><i style={{ transform: `scaleX(${pct / 100})` }} /></div>}</div>
      {w.admin && s.need === 'core' && offer && <Btn kind={brief ? 'soft' : 'main'} icon="download" first={first} id="fix" busy={!!at} onClick={() => void install()}>{at ? (pct ? `${pct}%` : 'Installing') : failed ? 'Try again' : 'Set it up'}</Btn>}
      {w.admin && s.need === 'bios' && <Btn kind="main" icon="folder" first={first} id="fix" onClick={() => w.go({ at: 'admin', q: 'bios' })}>Add the file</Btn>}
      {w.admin && s.need === 'emulator' && <Btn kind="main" icon="settings" first={first} id="fix" onClick={() => void host().navigate({ page: 'wittyplay-emulators' })}>Set it up</Btn>}
    </section>
  )
}

export function Consoles({ known, error, retry }: { known: boolean; error: string; retry: () => void }) {
  const w = useWorld()
  const [all, setAll] = useState(false)
  if (error) return <Failed what="The consoles" why={error} retry={retry} />
  if (!known) return <Wait what="Looking at your consoles" />
  const mine = w.consoles.filter((c) => c.totalGames), rest = w.consoles.filter((c) => !c.totalGames)
  const order = (l: GameConsole[]) => [...l].sort((a, b) => (a.launched ?? 9999) - (b.launched ?? 9999))
  return (
    <>
      <Head title="Consoles" sub={mine.length ? `${count(mine.length, 'console')} with games, from the oldest to the newest` : 'All of these play here. A console shows its games once you have some for it'} />
      {!!mine.length && <div className="w-consoles">{order(mine).map((c, i) => <ConsoleTile key={c.id} c={c} first={i === 0} />)}</div>}
      {!!rest.length && (all || !mine.length ? <>{!!mine.length && <h2 className="w-sub">Also played here, when you have games for them</h2>}<div className="w-consoles">{order(rest).map((c, i) => <ConsoleTile key={c.id} c={c} first={!mine.length && i === 0} />)}</div></>
        : <div className="w-acts w-mid"><Btn id="more-consoles" icon="plus" onClick={() => setAll(true)}>{`Show ${rest.length} consoles without games`}</Btn></div>)}
    </>
  )
}

export function ConsolePage({ id }: { id: string }) {
  const w = useWorld()
  const [, again] = useState(0)
  const [fresh, setFresh] = useState<GameConsole | null>(null)
  const c = fresh ?? w.consoleOf(id)
  useEffect(() => { w.ambient(null, id) }, [id]) // eslint-disable-line react-hooks/exhaustive-deps
  if (!c) return w.consoles.length ? <Empty title="That console isn’t here" text="It may have been taken away by the person who looks after this server."><Btn kind="main" first onClick={w.back}>Back</Btn></Empty> : <Wait />
  const s = stateOf(c)
  const cap = c.capabilities
  const facts = [years(c), cap && `${cap.input.multitap ?? cap.input.ports} players`, cap?.screens.count === 2 ? 'Two screens' : '', c.media === 'disc' ? 'Discs' : c.media === 'pocket' ? 'Handheld' : 'Cartridges'].filter(Boolean)
  return (
    <>
      <header className="w-console-head" style={colours(c.id)}>
        <ConsoleArt c={c} />
        <div><h1>{c.name}</h1><p>{facts.join(' · ')}</p>{s.tone === 'ok' && <p className="w-state ok"><Icon name="check" />{s.word}</p>}{c.speed && <p className="w-note"><Icon name={c.speed.verdict === 'may-be-slow' ? 'warn' : 'info'} /><span><b>{c.speed.title}.</b> {c.speed.text}</span></p>}</div>
      </header>
      <Fix c={c} first onFixed={() => { void getConsoles().then((l) => { setFresh(l.find((x) => x.id === id) ?? null); again((n) => n + 1) }) }} />
      {c.totalGames ? <Shelves console={id} first={s.tone === 'ok'} /> : <Empty art={<span />} title="No games for it yet" text={w.admin ? `Put ${c.short} games of your own in your games folder. They show up here after the next look through the folder.` : 'They show up here once the person who looks after this server adds some.'} />}
    </>
  )
}
