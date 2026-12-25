// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Home, understood in five seconds: one big Continue, then what was played, the consoles, and what is new.
import { useEffect, useState } from 'react'
import { useUserPref } from '../../host/ui/userPrefs'
import { useBinaryUrl } from '../../pictures'
import { useInputKind } from '../../../prompts'
import { ConsoleArt, Shell } from '../art'
import { Icon } from '../icons'
import { SetUp } from './SetUp'
import { playPc, usePcCover, usePcGames } from '../pc'
import { Btn, Waiting, inviting, stuckIn, ConsoleTile, count, Empty, Failed, GameTile, keyOf, M, nameOf, NoGames, onPc, placeOf, playGame, readyFirst, Row, stateOf, useAsk, usePicture, useWorld, WaitRow, when, type Game, type HomeData } from '../kit'

function Continue({ c }: { c: HomeData['continue'][number] }) {
  const w = useWorld()
  const g = c.item, con = w.consoleOf(g.console)
  const [cover] = usePicture(g.id, 'poster', 640)
  const thumb = useBinaryUrl(c.save?.hasThumb ? `${M}/games/${g.id}/saves/${c.save.slot}/thumb` : null, c.save?.updatedAt)
  useEffect(() => { w.ambient(g.id, g.console) }, [g.id]) // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <section className="w-hero" aria-label="Continue" data-block>
      <div className="w-hero-cover"><Shell console={g.console || ''} media={con?.media} style={w.look.pictures} mark={g.title} src={cover} short={con?.short ?? ''} tilt /></div>
      <div className="w-hero-words">
        <p className="w-eyebrow">{c.save ? 'Pick up where you left off' : 'Play again'}</p>
        <h1 dir="auto">{g.title}</h1>
        <p className="w-hero-line"><span>{con && nameOf(con)}</span>{!!c.lastPlayed && <span><Icon name="clock" />{`Played ${when(c.lastPlayed)}`}</span>}</p>
        <div className="w-acts"><Btn kind="main" big first id="continue" icon="play" onClick={() => w.play({ item: g.id, resume: true })}>{c.save ? 'Continue' : 'Play'}</Btn><Btn big id="hero-more" onClick={() => w.go({ at: 'game', item: g.id, title: g.title })}>Details</Btn></div>
      </div>
      <div className="w-hero-screen">{thumb ? <span><img src={thumb} alt="The moment you stopped at" /></span> : con && <ConsoleArt c={con} />}</div>
    </section>
  )
}

/** The big one, when it is a game of a PC: running now, or the last one played. */
function ContinuePc({ g }: { g: Game }) {
  const w = useWorld()
  const pc = g.pc!
  const cover = usePcCover(pc, 640)
  useEffect(() => { w.ambient(null, 'pc') }, [pc.key]) // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <section className="w-hero" aria-label="Continue" data-block>
      <div className="w-hero-cover"><Shell console="pc" media="disc" style={w.look.pictures} mark={g.title} src={cover} short="PC" tilt /></div>
      <div className="w-hero-words">
        <p className="w-eyebrow">{pc.running ? 'Running now' : 'Play again'}</p>
        <h1 dir="auto">{g.title}</h1>
        <p className="w-hero-line"><span>{onPc(pc)}</span>{!!g.lastPlayed && <span><Icon name="clock" />{`Played ${when(g.lastPlayed)}`}</span>}</p>
        <div className="w-acts"><Btn kind="main" big first id="continue" icon="play" onClick={() => playPc(pc)}>{pc.running ? 'Continue' : 'Play'}</Btn><Btn big id="hero-more" onClick={() => w.go(placeOf(g))}>Details</Btn></div>
      </div>
      <div className="w-hero-screen"><ConsoleArt c={{ id: 'pc', media: 'disc' }} /></div>
    </section>
  )
}

/** Before anything was played: what this place is, and the one game to begin with. */
function Begin({ g, total }: { g: Game; total: number }) {
  const w = useWorld()
  const con = w.consoleOf(g.console)
  const [art] = usePicture(g.pc ? undefined : g.id, 'poster', 640)
  const pcArt = usePcCover(g.pc, 640)
  const cover = g.pc ? pcArt : art
  const n = w.consoles.filter((c) => c.totalGames).length
  return (
    <section className="w-hero" aria-label="Start here" data-block>
      <div className="w-hero-cover"><Shell console={g.console || ''} media={g.pc ? 'disc' : con?.media} style={w.look.pictures} mark={g.title} src={cover} short={g.pc ? 'PC' : con?.short ?? ''} tilt /></div>
      <div className="w-hero-words">
        <p className="w-eyebrow">Ready to play</p>
        <h1 dir="auto">{g.title}</h1>
        <p className="w-hero-line">{g.pc ? onPc(g.pc) : [con && nameOf(con), g.genres?.[0], g.year].filter(Boolean).join(' · ')}</p>
        <p className="w-hero-text">{total && !g.pc ? `One of ${count(total, 'game')} on ${count(n, 'console')} here. Nothing to install: press Play.` : 'Nothing to install: press Play.'}</p>
        <div className="w-acts"><Btn kind="main" big first id="continue" icon="play" onClick={() => (g.pc ? playGame(w, g) : w.play({ item: g.id }))}>Play</Btn><Btn big id="hero-all" onClick={() => w.section({ at: 'games' })}>See all games</Btn></div>
      </div>
      <div className="w-hero-screen">{con && <ConsoleArt c={con} />}</div>
    </section>
  )
}

function Welcome({ done }: { done: () => void }) {
  const w = useWorld()
  const input = useInputKind()
  const move = input.kind === 'pad' ? 'Move with the stick or the arrows' : input.kind === 'remote' ? 'Move with the arrows, choose with OK' : input.kind === 'keyboard' ? 'Move with the arrow keys, choose with Enter' : 'Press a picture to open a game'
  return (
    <section className="w-welcome" aria-label="Welcome" data-block>
      <div><h2>Welcome, {w.name}</h2><p>This is your games room. Three things are enough to know.</p></div>
      <ol><li><Icon name="consoles" /><span>{move}</span></li><li><Icon name="play" /><span>Play starts at once, and your place is kept when you leave</span></li><li><Icon name="look" /><span>Settings has themes, sizes and your controllers</span></li></ol>
      <div className="w-acts"><Btn id="welcome-ok" kind="main" onClick={done}>Got it</Btn><Btn id="welcome-look" kind="quiet" icon="look" onClick={() => { done(); w.section({ at: 'settings' }); w.go({ at: 'look' }) }}>Choose a theme</Btn></div>
    </section>
  )
}

/** The newest of the library with the PCs' games among them, every third. */
const mixed = (library: Game[], pc: Game[]) => {
  const out: Game[] = []
  for (let i = 0, p = 0; i < library.length || p < pc.length;) { if (i < library.length) out.push(library[i++]); if (i < library.length) out.push(library[i++]); if (p < pc.length) out.push(pc[p++]) }
  return out
}

export function Home() {
  const w = useWorld()
  const { data, error, retry } = useAsk<HomeData>('/games/home')
  const [seen, setSeen] = useUserPref('worldWelcome', 0)
  const { games: pc, waiting: pcWaiting } = usePcGames()
  // The PCs are waited for a moment, so the big one doesn't change under the person's hand; a slow PC comes in after.
  const [waited, setWaited] = useState(false)
  useEffect(() => { const t = window.setTimeout(() => setWaited(true), 1500); return () => window.clearTimeout(t) }, [])
  if (error) return <Failed what="Your games" why={error} retry={retry} />
  if (!data || (pcWaiting && !waited)) return <><section className="w-hero w-hero-wait" aria-hidden="true" /><WaitRow /></>
  const total = w.consoles.reduce((n, c) => n + (c.totalGames ?? 0), 0)
  if (!data.recent.length && !data.continue.length && !pc.length) return (
    pcWaiting ? <WaitRow /> : <NoGames />
  )
  const consoles = w.consoles.filter((c) => c.totalGames).sort((a, b) => Number(!!b.ready) - Number(!!a.ready) || (b.totalGames ?? 0) - (a.totalGames ?? 0))
  const playable = (g: Game) => { const c = w.consoleOf(g.console); return !!c && stateOf(c).tone === 'ok' }
  // Something made to be played comes before a tool to test a television with.
  const all_ = [...data.recent, ...data.hero]
  const start = inviting(all_.filter(playable))[0] ?? pc[0] ?? inviting(all_)[0]
  const stuck = stuckIn(w.consoles) && !pc.length
  // The big one is a PC game while it runs, or when it was played after the last of the others.
  const pcLast = [...pc].filter((g) => g.pc?.running || g.lastPlayed).sort((a, b) => Number(!!b.pc?.running) - Number(!!a.pc?.running) || (b.lastPlayed ?? 0) - (a.lastPlayed ?? 0))[0]
  const last = data.continue[0]
  const pcFirst = !!pcLast && (!!pcLast.pc?.running || !last || (pcLast.lastPlayed ?? 0) > (last.lastPlayed ?? 0))
  const played = [...data.continue.slice(pcFirst ? 0 : 1).map((p) => ({ g: p.item, at: p.lastPlayed })), ...pc.filter((g) => g.lastPlayed && !(pcFirst && g === pcLast)).map((g) => ({ g, at: g.lastPlayed! }))].sort((a, b) => b.at - a.at)
  const tiles = played.map((p) => <GameTile key={keyOf(p.g)} g={p.g} sub={p.at ? when(p.at) : undefined} />)
  const all = { label: 'All games', go: () => w.section({ at: 'games' }) }
  // One or two games are no row of their own: they lead the one with what is new.
  const few = played.length > 0 && played.length < 3
  const had = new Set((few ? [...(pcFirst ? [pcLast] : [last?.item]), ...played.map((p) => p.g)] : pcFirst ? [pcLast] : []).map((g) => g && keyOf(g)))
  const fresh = <Row title={few ? 'Recent and new' : 'Recently added'} all={all}>{few && tiles}{mixed(readyFirst(inviting(data.recent), w.consoleOf), pc).filter((g) => !had.has(keyOf(g))).slice(0, 24).map((g) => <GameTile key={keyOf(g)} g={g} />)}</Row>
  const classics = data.recent.filter((g) => g.year && g.year < 2000)
  return (
    <>
      {/* A phone's way into the game on the television. */}
      {window.matchMedia?.('(pointer: coarse)').matches && <Btn kind="soft" big icon="together" id="join-code" className="w-join-code" onClick={() => w.section({ at: 'together' })}>Join with a code</Btn>}
      {stuck ? <SetUp g={start} consoles={consoles} /> : pcFirst ? <ContinuePc g={pcLast} /> : last ? <Continue c={last} /> : <Begin g={start} total={total} />}
      {!seen && !stuck && <Welcome done={() => void setSeen(1)} />}
      {!stuck && <Waiting />}
      <div className="w-rows">
      {played.length > 2 ? <Row title="Recently played">{tiles}</Row> : fresh}
      {!!consoles.length && <Row title="Your consoles" kind="consoles" all={{ label: 'All consoles', go: () => w.section({ at: 'consoles' }) }}>{consoles.map((c) => <ConsoleTile key={c.id} c={c} small />)}</Row>}
      {played.length > 2 && fresh}
      {(!!data.favourites.length || pc.some((g) => g.favourite)) && <Row title="Your favorites">{[...data.favourites.map((g) => ({ ...g, favourite: true })), ...pc.filter((g) => g.favourite)].map((g) => <GameTile key={keyOf(g)} g={g} />)}</Row>}
      {classics.length > 4 && <Row title="Classics">{classics.map((g) => <GameTile key={g.id} g={g} />)}</Row>}
      {[...data.shelves.filter((s) => s.kind === 'genre' && s.items.length > 3 && !/Utility|Demo/.test(s.name)).slice(0, 2), ...data.shelves.filter((s) => s.kind === 'series' && s.items.length > 1).slice(0, 2)].map((s) => <Row key={s.name} title={s.name} all={{ label: `All ${s.count}`, go: () => w.go({ at: 'games', genre: s.kind === 'genre' ? s.name : undefined, title: s.name }) }}>{s.items.map((g) => <GameTile key={g.id} g={g} />)}</Row>)}
      </div>
      <div className="w-end" aria-hidden="true"><ConsoleArt c={{ id: 'gb', media: 'pocket' }} /><ConsoleArt c={{ id: 'snes', media: 'cart' }} /><ConsoleArt c={{ id: 'dc', media: 'disc' }} /></div>
    </>
  )
}
