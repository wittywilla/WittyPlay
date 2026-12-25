// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Together: who is playing and joining them. Memories: the screenshots and saves of every game.
import { Fragment, useState } from 'react'
import { useUserPref } from '../../host/ui/userPrefs'
import { api } from '../../api'
import { useBinaryUrl } from '../../pictures'
import { ask as askFirst, Dialog } from '../../host/ui/Overlay'
import { host } from '../../bridge'
import { binaryUrl } from '../../api'
import { Icon } from '../icons'
import { Btn, count, Empty, Failed, GameTile, Head, M, OnOff, Pick, readyFirst, Row, useAsk, usePicture, useWorld, Wait, when, type HomeData } from '../kit'
import { useInputKind } from '../../../prompts'

type Friend = { id: number; name: string; state: 'playing' | 'online' | 'away' | 'offline'; game?: string; item?: number }
type Joined = { sid: string; itemId: number; seat: number; title: string; yours: boolean; away?: boolean }
type Invite = { id: string; from?: string; fromName?: string; title?: string; game?: string; itemId?: number; item?: number }
const SAYS: Record<Friend['state'], string> = { playing: 'Playing', online: 'Here now', away: 'Away', offline: 'Not here' }

export function Together() {
  const w = useWorld()
  const friends = useAsk<Friend[]>('/games/online/friends')
  const invites = useAsk<{ received: Invite[]; sent: Invite[] }>('/games/online/invites')
  const input = useInputKind()
  const [code, setCode] = useState('')
  const [joining, setJoining] = useState(false)
  // On a phone or tablet, joining asks what this screen should be.
  const [joined, setJoined] = useState<Joined | null>(null)
  const join = async () => {
    if (!code.trim()) return
    setJoining(true)
    try {
      const a = await api.post<Joined>(`${M}/play/join`, { code: code.trim() })
      // Someone who can only watch has nothing to press.
      if (window.matchMedia?.('(pointer: coarse)').matches && (a.seat >= 0 || a.yours)) setJoined(a)
      else w.play({ item: a.itemId, join: a.sid })
    } catch (e: any) {
      w.say(e?.status === 403 || e?.status === 429 ? e.message : 'No game has that code now. Ask for a new one.')
    } finally { setJoining(false) }
  }
  const playAs = (pad: boolean) => { const a = joined!; setJoined(null); w.play({ item: a.itemId, join: a.sid, pad }) }
  // A phone in the same house is a controller; away from home, or on a tablet, the picture comes too.
  const padFirst = !!joined && !joined.away && Math.min(window.innerWidth, window.innerHeight) < 600
  const notNow = () => { if (joined && !joined.yours) void api.del(`${M}/play/${encodeURIComponent(joined.sid)}/seats/me`).catch(() => {}); setJoined(null) }
  const list = [...(friends.data ?? [])].sort((a, b) => ['playing', 'online', 'away', 'offline'].indexOf(a.state) - ['playing', 'online', 'away', 'offline'].indexOf(b.state))
  const received = invites.data?.received ?? []
  const playing = list.filter((f) => f.state === 'playing')
  // Only games known to be for two or more.
  const two = useAsk<{ items: HomeData['recent'] }>('/games?players=2&limit=24&offset=0')
  const party = readyFirst(two.data?.items ?? [], w.consoleOf)
  return (
    <>
      <Head title="Together" sub="On one sofa, or each at home" />
      {joined && <Dialog title="You’re in" size="sm" className="w-sheet w-joined" onClose={notNow} actions={<><Btn kind={padFirst ? 'main' : undefined} first={padFirst} big icon="consoles" onClick={() => playAs(true)}>Controller only</Btn><Btn kind={padFirst ? undefined : 'main'} first={!padFirst} big icon="play" onClick={() => playAs(false)}>Picture and controls</Btn></>}>
        <p>{joined.yours ? `Use this phone to play ${joined.title}.` : `You are Player ${joined.seat + 1} in ${joined.title}.`}</p>
      </Dialog>}
      {received.map((i) => <section key={i.id} className="w-fix good"><Icon name="together" /><div><b>{i.fromName || i.from || 'A friend'} asks you to play</b><p>{i.title || i.game}</p></div><Btn kind="main" onClick={() => w.play({ item: Number(i.itemId ?? i.item), invite: i.id })}>Join</Btn><Btn kind="quiet" onClick={() => void api.del(`${M}/games/online/invites/${encodeURIComponent(i.id)}`).then(invites.retry, invites.retry)}>Not now</Btn></section>)}
      <div className="w-two level">
        <section className="w-panel w-way" data-block><Icon name="together" /><h2>Join with a code</h2>
          <p className="w-soft">Someone who is playing finds a code in the game’s menu, under Controllers. Type it here to join them.</p>
          <form className="w-code" onSubmit={(e) => { e.preventDefault(); void join() }}><input data-first={input.kind !== 'remote' || undefined} aria-label="Code" placeholder="Code" autoComplete="off" autoCapitalize="characters" maxLength={16} value={code} onChange={(e) => setCode(e.target.value.toUpperCase())} /><Btn kind="main" busy={joining} disabled={!code.trim()} onClick={() => void join()}>Join</Btn></form>
        </section>
        <section className="w-panel" data-block><header><h2>Playing right now</h2></header>
          {friends.error ? <p className="w-soft">Your friends didn’t arrive. <button type="button" className="w-link" onClick={friends.retry}>Try again</button></p>
            : playing.length ? <ul className="w-friends">{playing.map((f) => <li key={f.id} className={f.state}><span className="w-face" aria-hidden="true">{[...f.name][0]?.toUpperCase()}</span><span><b dir="auto">{f.name}</b><small>{f.game ? `Playing ${f.game}` : 'Playing'}</small></span>{!!f.item && <Btn kind="soft" onClick={() => w.go({ at: 'game', item: f.item, title: f.game })}>See the game</Btn>}</li>)}</ul>
              : <p className="w-soft">Nobody is playing just now. Friends show here when they play, if they let others see it.</p>}
        </section>
      </div>
      <section className="w-panel w-way" data-block><Icon name="consoles" /><h2>On this sofa</h2>
          <p className="w-soft">Turn on a second controller and press any button on it. It becomes player 2, in every game made for more than one.</p>
          <div className="w-acts"><Btn id="two" icon="games" onClick={() => w.section({ at: 'games' })}>Choose a game</Btn></div>
      </section>
      {list.length > playing.length && <section className="w-panel" data-block><header><h2>Friends</h2></header>
        <ul className="w-friends">{list.filter((f) => f.state !== 'playing').map((f) => <li key={f.id} className={f.state}><span className="w-face" aria-hidden="true">{[...f.name][0]?.toUpperCase()}</span><span><b dir="auto">{f.name}</b><small>{SAYS[f.state]}</small></span></li>)}</ul>
      </section>}
      {!!party.length && <Row title="Made for two or more">{party.map((g) => <GameTile key={g.id} g={g} />)}</Row>}
    </>
  )
}

type Memory = { kind: 'save' | 'shot' | 'clip'; item: number; title: string; console?: string; at: number; name: string; slot?: number; hasThumb: boolean; called?: string; shared?: boolean; size?: number; of?: number; by?: string }
const fileOf = (m: Memory) => `${M}/games/${m.item}/shots/${encodeURIComponent(m.name)}`
const pathOf = (m: Memory) => (m.kind === 'shot' ? `${fileOf(m)}${m.of ? `?of=${m.of}` : ''}` : m.kind === 'save' && m.hasThumb ? `${M}/games/${m.item}/saves/${m.slot}/thumb` : null)
const keyFor = (m: Memory) => `m${m.of ?? ''}${m.item}${m.kind}${m.name}${m.slot ?? ''}`
const WORD = { shot: 'screenshot', clip: 'clip', save: 'save' } as const
const megabytes = (n: number) => `${n && n < 1e6 ? 1 : Math.round(n / (1 << 20))} MB`

function Picture({ m, open, first }: { m: Memory; open: () => void; first?: boolean }) {
  const shot = useBinaryUrl(pathOf(m), m.at)
  const [cover] = usePicture(pathOf(m) ? undefined : m.item, 'poster', 480)
  const [bad, setBad] = useState('')
  const src = [shot, cover].find((u) => u && u !== bad)
  return <button type="button" className="w-save" data-first={first || undefined} data-key={keyFor(m)} onClick={open}><span className="w-save-screen">{src ? <img src={src} alt="" onError={() => setBad(src)} /> : <Icon name={m.kind === 'save' ? 'save' : 'memories'} />}{m.kind === 'save' && <em className="w-badge"><Icon name="save" />Save</em>}{m.kind === 'clip' && <em className="w-badge"><Icon name="play" />Clip</em>}</span><b dir="auto">{m.called || m.title}</b><small>{m.by ? `From ${m.by} · ` : ''}{when(m.at)}</small></button>
}

export function Memories() {
  const w = useWorld()
  const { data, error, retry } = useAsk<Memory[]>('/games/memories')
  const space = useAsk<{ used: number; limit: number }>('/games/memories/space')
  const [kind, setKind] = useState<'all' | 'shot' | 'clip' | 'save'>('all')
  const [open, setOpen] = useState<Memory | null>(null)
  const [byGame, setByGame] = useUserPref('worldMemoriesByGame', false)
  if (error) return <><Head title="Memories" /><Failed what="Your memories" why={error} retry={retry} /></>
  if (!data) return <><Head title="Memories" /><Wait /></>
  const list = data.filter((m) => kind === 'all' || m.kind === kind)
  const change = async (m: Memory, body: { title?: string; shared?: boolean }) => {
    try {
      await api.patch(fileOf(m), body)
      setOpen({ ...m, ...(body.title !== undefined && { called: body.title }), ...(body.shared !== undefined && { shared: body.shared }) })
      retry()
    } catch { w.say('That could not be kept. Try again.') }
  }
  const remove = async (m: Memory) => {
    if (!await askFirst({ title: `Delete this ${WORD[m.kind]}?`, body: 'It is gone for good.', confirm: 'Delete', danger: true })) return
    try { await api.del(m.kind === 'save' ? `${M}/games/${m.item}/saves/${m.slot}` : fileOf(m)); setOpen(null); retry(); space.retry() } catch { w.say('It could not be deleted. Try again.') }
  }
  const keep = async (m: Memory) => {
    try {
      const path = m.kind === 'clip' ? `${fileOf(m)}${m.of ? `?of=${m.of}` : ''}` : pathOf(m)!
      const b = await (await fetch(await binaryUrl(path, m.at))).blob()
      const ext = m.name.split('.').pop() || 'png'
      const type = ext === 'png' ? 'image/png' : `video/${ext}`
      await host().save({ name: `${(m.called || m.title).replace(/[^\p{L}\p{N} ._-]+/gu, '').slice(0, 80) || 'Memory'}.${ext}`, type, data: b })
    } catch { w.say('It could not be downloaded here.') }
  }
  const counts = (['shot', 'clip', 'save'] as const).map((k) => [data.filter((m) => m.kind === k && !m.of).length, WORD[k]] as const).filter(([n]) => n).map(([n, one]) => count(n, one)).join(', ')
  // By game: each game under its own name, the one with the newest memory first.
  const games = byGame ? [...list.reduce((m, x) => m.set(x.item, [...(m.get(x.item) ?? []), x]), new Map<number, Memory[]>()).values()] : [list]
  const disk = space.data?.used ? ` · screenshots and clips take ${megabytes(space.data.used)} of ${megabytes(space.data.limit)}` : ''
  return (
    <>
      <Head title="Memories" sub={counts ? `${counts}${disk}` : undefined} />
      {!data.length ? <Empty title="Nothing to look back on yet" text="A screenshot or clip you take in a game’s menu, and every place you save, shows here."><Btn kind="main" first onClick={() => w.section({ at: 'games' })}>Find a game</Btn></Empty> : <>
        <div className="w-tools"><Pick label="Show" hidden value={kind} options={[{ value: 'all', label: 'Everything' }, { value: 'shot', label: 'Screenshots' }, { value: 'clip', label: 'Clips' }, { value: 'save', label: 'Saves' }]} onChange={setKind} /><Pick label="Order" hidden value={byGame ? 'game' : 'new'} options={[{ value: 'new', label: 'Newest' }, { value: 'game', label: 'By game' }]} onChange={(v) => void setByGame(v === 'game')} /></div>
        {!list.length && <p className="w-soft">None of these yet.</p>}
        {games.map((of, g) => <Fragment key={of[0]?.item ?? 0}>
          {byGame && of[0] && <h2 className="w-sub" dir="auto" style={{ marginTop: 24 }}>{of[0].title}</h2>}
          <div className="w-saves wide memories">{of.map((m, i) => <Picture key={keyFor(m)} m={m} first={g === 0 && i === 0} open={() => setOpen(m)} />)}</div>
        </Fragment>)}
      </>}
      {open && <Dialog title={open.called || open.title} size="wide" className="w-memory w-sheet" onClose={() => setOpen(null)} actions={<><Btn kind="main" icon="play" onClick={() => w.play(open.kind === 'save' ? { item: open.item, slot: open.slot } : { item: open.item, resume: true })}>{open.kind === 'save' ? 'Continue from here' : 'Play the game'}</Btn>{open.kind !== 'save' && <Btn icon="download" onClick={() => void keep(open)}>Download</Btn>}{!open.of && <Btn kind="quiet" className="w-away" icon="trash" onClick={() => void remove(open)}>Delete</Btn>}</>}>
        <Big m={open} />
        {open.of ? <p className="w-soft">{open.title}, from {open.by || 'someone in the house'}.</p> : open.kind !== 'save' && <div className="w-mine" key={keyFor(open)}>
          <label><span>Name</span><input dir="auto" maxLength={80} defaultValue={open.called} placeholder={open.title} onBlur={(e) => { const v = e.target.value.trim(); if (v !== (open.called ?? '')) void change(open, { title: v }) }} onKeyDown={(e) => { if (e.key === 'Enter') e.currentTarget.blur() }} /></label>
          <OnOff label="Show it to everyone in the house" help="Others who may play this game can look at it. Only you can delete it." on={!!open.shared} onChange={(on) => void change(open, { shared: on })} />
        </div>}
      </Dialog>}
    </>
  )
}
function Big({ m }: { m: Memory }) {
  const src = useBinaryUrl(m.kind === 'clip' ? `${fileOf(m)}${m.of ? `?of=${m.of}` : ''}` : pathOf(m), m.at)
  if (!src) return <p className="w-soft">{m.kind === 'save' && !m.hasThumb ? 'This save has no picture.' : 'Loading…'}</p>
  // A clip waits to be asked, and starts silent.
  return m.kind === 'clip' ? <video className="w-big" src={src} controls muted playsInline /> : <img className="w-big" src={src} alt={`${m.title}, ${when(m.at)}`} />
}
