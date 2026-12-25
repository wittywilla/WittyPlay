// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The page of a game on a gaming PC: the same shape as any game's, with what a PC changes said before Play.
import { useEffect } from 'react'
import { Shell } from '../art'
import { Icon } from '../icons'
import { Btn, Empty, onPc, useWorld, Wait } from '../kit'
import { likePc, playPc, usePcCover, usePcGames } from '../pc'
import { Players } from './Game'

/** What the PC's state means for playing: nothing to say, a note, or that it can't be played yet. */
function said(state: string, pc: string, running: boolean): { note?: string; stop?: string } {
  if (running || state === 'Ready' || state === 'Online' || state === 'Checking') return {}
  if (state === 'Asleep') return { note: `${pc} is asleep. Play wakes it first, which takes about a minute.` }
  if (state === 'Playing') return { note: `Something else is running on ${pc}. It has to be ended before this one can start.` }
  if (state === 'Not paired' || state === 'Needs pairing' || state === 'Not trusted') return { stop: `${pc} needs to be paired again before it can play.` }
  return { stop: `${pc} isn’t answering for games right now. Check that it is on and its game streaming is running.` }
}

export function PcDetail({ id }: { id: string }) {
  const w = useWorld()
  const { games, waiting, retry } = usePcGames()
  const g = games.find((x) => x.pc?.key === id)
  const cover = usePcCover(g?.pc, 640)
  useEffect(() => { w.ambient(null, 'pc') }, [id]) // eslint-disable-line react-hooks/exhaustive-deps
  if (!g?.pc) {
    return waiting ? <Wait what="Opening the game" />
      : <div className="w-alone"><Empty title="This game isn’t there now" text="Its PC may have been removed, or no longer offers it."><Btn kind="main" first onClick={() => w.section({ at: 'games' })}>All games</Btn></Empty></div>
  }
  const pc = g.pc
  const { note, stop } = said(pc.state, pc.pc, pc.running)
  return (
    <>
      <section className="w-game" data-block>
        <div className="w-game-cover"><Shell console="pc" media="disc" style={w.look.pictures} src={cover} title={g.title} short="PC" tilt /></div>
        <div className="w-game-words">
          <h1 dir="auto">{g.title}</h1>
          <p className="w-hero-line">PC game · {onPc(pc)}</p>
          {stop && <section className="w-fix"><Icon name="warn" /><div><b>It can’t be played yet</b><p>{stop}</p></div></section>}
          {note && <p className="w-note"><Icon name="info" />{note}</p>}
          <div className="w-acts">
            {stop ? <Btn kind="main" big first id="play" onClick={retry}>Check again</Btn>
              : <Btn kind="main" big first icon="play" id="play" onClick={() => playPc(pc)}>{pc.running ? 'Continue' : 'Play'}</Btn>}
            <Btn big icon={g.favourite ? 'heart-on' : 'heart'} id="heart" label={g.favourite ? 'Take out of your favorites' : 'Add to your favorites'} pressed={!!g.favourite} onClick={() => likePc(pc.key, !g.favourite)} />
          </div>
        </div>
      </section>
      <div className="w-two">
        <section className="w-panel" data-block><header><h2>Who is playing</h2></header><Players most={4} /></section>
        <section className="w-panel" data-block><header><h2>How it plays</h2></header>
          <p className="w-soft">The game runs on {pc.pc} and you see and control it here. Its buttons and saves are the game’s own. Back opens the menu, where you can leave it running or end it.</p>
        </section>
      </div>
    </>
  )
}
