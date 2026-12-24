// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Home, understood in five seconds: one big Continue, then what was played, the consoles, and what is new.
import { useEffect } from 'react'
import { useUserPref } from '../../host/ui/userPrefs'
import { useBinaryUrl } from '../../pictures'
import { useInputKind } from '../../../prompts'
import { ConsoleArt, Shell } from '../art'
import { Icon } from '../icons'
import { Btn, ConsoleTile, count, Empty, Failed, GameTile, M, Row, stateOf, useAsk, usePicture, useWorld, WaitRow, when, type Game, type HomeData } from '../kit'

function Continue({ c }: { c: HomeData['continue'][number] }) {
  const w = useWorld()
  const g = c.item, con = w.consoleOf(g.console)
  const [cover] = usePicture(g.id, 'poster', 640)
  const thumb = useBinaryUrl(c.save?.hasThumb ? `${M}/games/${g.id}/saves/${c.save.slot}/thumb` : null, c.save?.updatedAt)
  useEffect(() => { w.ambient(g.id, g.console) }, [g.id]) // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <section className="w-hero" aria-label="Continue" data-block>
      <div className="w-hero-cover"><Shell console={g.console || ''} media={con?.media} style={w.look.pictures} src={cover} title={g.title} short={con?.short ?? ''} tilt /></div>
      <div className="w-hero-words">
        <p className="w-eyebrow">{c.save ? 'Go on where you stopped' : 'Play again'}</p>
        <h1 dir="auto">{g.title}</h1>
        <p className="w-hero-line">{[con?.name, c.lastPlayed ? `played ${when(c.lastPlayed)}` : '', c.plays > 1 ? `${c.plays} times` : ''].filter(Boolean).join(' · ')}</p>
        <div className="w-acts"><Btn kind="main" big first id="continue" icon="play" onClick={() => w.play({ item: g.id, resume: true })}>{c.save ? 'Continue' : 'Play'}</Btn><Btn big id="hero-more" onClick={() => w.go({ at: 'game', item: g.id, title: g.title })}>Details</Btn></div>
      </div>
      <div className="w-hero-screen">{thumb ? <span><img src={thumb} alt="The moment you stopped at" /></span> : con && <ConsoleArt c={con} />}</div>
    </section>
  )
}

/** Before anything was played: what this place is, and the one game to begin with. */
function Begin({ g, total }: { g: Game; total: number }) {
  const w = useWorld()
  const con = w.consoleOf(g.console)
  const [cover] = usePicture(g.id, 'poster', 640)
  const n = w.consoles.filter((c) => c.totalGames).length
  return (
    <section className="w-hero" aria-label="Start here" data-block>
      <div className="w-hero-cover"><Shell console={g.console || ''} media={con?.media} style={w.look.pictures} src={cover} title={g.title} short={con?.short ?? ''} tilt /></div>
      <div className="w-hero-words">
        <p className="w-eyebrow">Ready to play</p>
        <h1 dir="auto">{g.title}</h1>
        <p className="w-hero-line">{[con?.name, g.genres?.[0], g.year].filter(Boolean).join(' · ')}</p>
        <p className="w-hero-text">{total ? `One of ${count(total, 'game')} on ${count(n, 'console')} here. Nothing to install: press Play.` : 'Nothing to install: press Play.'}</p>
        <div className="w-acts"><Btn kind="main" big first id="continue" icon="play" onClick={() => w.play({ item: g.id })}>Play</Btn><Btn big id="hero-all" onClick={() => w.section({ at: 'games' })}>See all games</Btn></div>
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

export function Home() {
  const w = useWorld()
  const { data, error, retry } = useAsk<HomeData>('/games/home')
  const [seen, setSeen] = useUserPref('worldWelcome', 0)
  if (error) return <Failed what="Your games" why={error} retry={retry} />
  if (!data) return <><section className="w-hero w-hero-wait" aria-hidden="true" /><WaitRow /></>
  const total = w.consoles.reduce((n, c) => n + (c.totalGames ?? 0), 0)
  if (!data.recent.length && !data.continue.length) return (
    <Empty title="No games here yet" text={w.admin ? 'Put games of your own in a folder, and add that folder as a games library. They appear here by themselves.' : 'The person who looks after this server has not added games yet. They appear here by themselves.'}>
      {w.admin && <Btn kind="main" first icon="plus" onClick={() => w.go({ at: 'admin' })}>Set up games</Btn>}
    </Empty>
  )
  const consoles = w.consoles.filter((c) => c.totalGames).sort((a, b) => Number(!!b.ready) - Number(!!a.ready) || (b.totalGames ?? 0) - (a.totalGames ?? 0))
  const playable = (g: Game) => { const c = w.consoleOf(g.console); return !!c && stateOf(c).tone === 'ok' }
  // Something made to be played comes before a tool to test a television with.
  const start = [...data.recent, ...data.hero].filter(playable).sort((a, b) => Number(/Utility|Demo/.test(String(a.genres))) - Number(/Utility|Demo/.test(String(b.genres))))[0] ?? data.recent[0]
  const last = data.continue[0]
  const played = data.continue.slice(1)
  const few = played.length > 0 && played.length < 4
  const recently = <Row title="Recently played">{played.map((p) => <GameTile key={p.item.id} g={p.item} sub={p.lastPlayed ? when(p.lastPlayed) : undefined} />)}</Row>
  const fresh = <Row title="New here" all={{ label: 'All games', go: () => w.section({ at: 'games' }) }}>{data.recent.slice(0, 24).map((g) => <GameTile key={g.id} g={g} />)}</Row>
  const classics = data.recent.filter((g) => g.year && g.year < 2000)
  return (
    <>
      {last ? <Continue c={last} /> : <Begin g={start} total={total} />}
      {!seen && <Welcome done={() => void setSeen(1)} />}
      {!!played.length && (few ? <div className="w-pair">{recently}{fresh}</div> : recently)}
      {!!consoles.length && <Row title="Your consoles" kind="consoles" all={{ label: 'All consoles', go: () => w.section({ at: 'consoles' }) }}>{consoles.map((c) => <ConsoleTile key={c.id} c={c} small />)}</Row>}
      {!few && fresh}
      {!!data.favourites.length && <Row title="Your favourites">{data.favourites.map((g) => <GameTile key={g.id} g={{ ...g, favourite: true }} />)}</Row>}
      {classics.length > 4 && <Row title="Classics">{classics.map((g) => <GameTile key={g.id} g={g} />)}</Row>}
      {data.shelves.filter((s) => s.items.length > 3 && !/Utility|Demo/.test(s.name)).slice(0, 2).map((s) => <Row key={s.name} title={s.name} all={{ label: `All ${s.count}`, go: () => w.go({ at: 'games', genre: s.kind === 'genre' ? s.name : undefined, title: s.name }) }}>{s.items.map((g) => <GameTile key={g.id} g={g} />)}</Row>)}
      <div className="w-end" aria-hidden="true"><ConsoleArt c={{ id: 'gb', media: 'pocket' }} /><ConsoleArt c={{ id: 'snes', media: 'cart' }} /><ConsoleArt c={{ id: 'dc', media: 'disc' }} /></div>
    </>
  )
}
