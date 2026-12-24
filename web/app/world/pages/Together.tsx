// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Together: who is playing and joining them. Memories: the screenshots and saves of every game.
import { useState } from 'react'
import { api } from '../../api'
import { useBinaryUrl } from '../../pictures'
import { ask as askFirst, Dialog } from '../../host/ui/Overlay'
import { host } from '../../bridge'
import { binaryUrl } from '../../api'
import { Icon } from '../icons'
import { Btn, count, Empty, Failed, GameTile, Head, M, Pick, readyFirst, Row, useAsk, usePicture, useWorld, Wait, when, type HomeData } from '../kit'
import { useInputKind } from '../../../prompts'

type Friend = { id: number; name: string; state: 'playing' | 'online' | 'away' | 'offline'; game?: string; item?: number }
type Invite = { id: string; from?: string; fromName?: string; title?: string; game?: string; itemId?: number; item?: number }
const SAYS: Record<Friend['state'], string> = { playing: 'Playing', online: 'Here now', away: 'Away', offline: 'Not here' }

export function Together() {
  const w = useWorld()
  const friends = useAsk<Friend[]>('/games/online/friends')
  const invites = useAsk<{ received: Invite[]; sent: Invite[] }>('/games/online/invites')
  const input = useInputKind()
  const [code, setCode] = useState('')
  const [joining, setJoining] = useState(false)
  const join = async () => {
    if (!code.trim()) return
    setJoining(true)
    try { const a = await api.post<{ sid: string; itemId: number }>(`${M}/play/join`, { code: code.trim() }); w.play({ item: a.itemId, join: a.sid }) }
    catch { w.say('No game has that code now. Ask for a new one.') } finally { setJoining(false) }
  }
  const list = [...(friends.data ?? [])].sort((a, b) => ['playing', 'online', 'away', 'offline'].indexOf(a.state) - ['playing', 'online', 'away', 'offline'].indexOf(b.state))
  const received = invites.data?.received ?? []
  const playing = list.filter((f) => f.state === 'playing')
  // Only games known to be for two or more.
  const two = useAsk<{ items: HomeData['recent'] }>('/games?players=2&limit=24&offset=0')
  const party = readyFirst(two.data?.items ?? [], w.consoleOf)
  return (
    <>
      <Head title="Together" sub="On one sofa, or each at home" />
      {received.map((i) => <section key={i.id} className="w-fix good"><Icon name="together" /><div><b>{i.fromName || i.from || 'A friend'} asks you to play</b><p>{i.title || i.game}</p></div><Btn kind="main" onClick={() => w.play({ item: Number(i.itemId ?? i.item), invite: i.id })}>Join</Btn><Btn kind="quiet" onClick={() => void api.del(`${M}/games/online/invites/${encodeURIComponent(i.id)}`).then(invites.retry, invites.retry)}>Not now</Btn></section>)}
      <div className="w-two level">
        <section className="w-panel w-way" data-block><Icon name="together" /><h2>From another home</h2>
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

type Memory = { kind: 'save' | 'shot'; item: number; title: string; console?: string; at: number; name: string; slot?: number; hasThumb: boolean }
const pathOf = (m: Memory) => (m.kind === 'shot' ? `${M}/games/${m.item}/shots/${encodeURIComponent(m.name)}` : m.hasThumb ? `${M}/games/${m.item}/saves/${m.slot}/thumb` : null)

function Picture({ m, open, first }: { m: Memory; open: () => void; first?: boolean }) {
  const shot = useBinaryUrl(pathOf(m), m.at)
  const [cover] = usePicture(pathOf(m) ? undefined : m.item, 'poster', 480)
  const [bad, setBad] = useState('')
  const src = [shot, cover].find((u) => u && u !== bad)
  return <button type="button" className="w-save" data-first={first || undefined} data-key={`m${m.item}${m.kind}${m.name}${m.slot ?? ''}`} onClick={open}><span className="w-save-screen">{src ? <img src={src} alt="" onError={() => setBad(src)} /> : <Icon name={m.kind === 'save' ? 'save' : 'memories'} />}{m.kind === 'save' && <em className="w-badge"><Icon name="save" />Save</em>}</span><b dir="auto">{m.title}</b><small>{when(m.at)}</small></button>
}

export function Memories() {
  const w = useWorld()
  const { data, error, retry } = useAsk<Memory[]>('/games/memories')
  const [kind, setKind] = useState<'all' | 'shot' | 'save'>('all')
  const [open, setOpen] = useState<Memory | null>(null)
  if (error) return <><Head title="Memories" /><Failed what="Your memories" why={error} retry={retry} /></>
  if (!data) return <><Head title="Memories" /><Wait /></>
  const list = data.filter((m) => kind === 'all' || m.kind === kind)
  const remove = async (m: Memory) => {
    if (!await askFirst({ title: m.kind === 'shot' ? 'Delete this screenshot?' : 'Delete this save?', body: 'It is gone for good.', confirm: 'Delete', danger: true })) return
    try { await api.del(m.kind === 'shot' ? `${M}/games/${m.item}/shots/${encodeURIComponent(m.name)}` : `${M}/games/${m.item}/saves/${m.slot}`); setOpen(null); retry() } catch { w.say('It could not be deleted. Try again.') }
  }
  const keep = async (m: Memory) => { try { const b = await (await fetch(await binaryUrl(pathOf(m)!, m.at))).blob(); await host().save({ name: `${m.title.replace(/[^\p{L}\p{N} ._-]+/gu, '').slice(0, 80) || 'Screenshot'}.png`, type: 'image/png', data: b }) } catch { w.say('It could not be downloaded here.') } }
  return (
    <>
      <Head title="Memories" sub={data.length ? (['shot', 'save'] as const).map((k) => [data.filter((m) => m.kind === k).length, k === 'shot' ? 'screenshot' : 'save'] as const).filter(([n]) => n).map(([n, one]) => count(n, one)).join(' and ') + ' you made · automatic saves stay on each game’s page' : undefined} />
      {!data.length ? <Empty title="Nothing to look back on yet" text="A screenshot you take in a game’s menu, and every place you save, shows here with its picture."><Btn kind="main" first onClick={() => w.section({ at: 'games' })}>Find a game</Btn></Empty> : <>
        <div className="w-tools"><Pick label="Show" hidden value={kind} options={[{ value: 'all', label: 'Everything' }, { value: 'shot', label: 'Screenshots' }, { value: 'save', label: 'Saves' }]} onChange={setKind} /></div>
        <div className="w-saves wide memories">{list.map((m, i) => <Picture key={`${m.item}${m.kind}${m.name}${m.slot}`} m={m} first={i === 0} open={() => setOpen(m)} />)}</div>
      </>}
      {open && <Dialog title={open.title} size="wide" className="w-memory" onClose={() => setOpen(null)} actions={<><Btn kind="main" icon="play" onClick={() => w.play(open.kind === 'save' ? { item: open.item, slot: open.slot } : { item: open.item, resume: true })}>{open.kind === 'save' ? 'Continue from here' : 'Play the game'}</Btn>{open.kind === 'shot' && <Btn icon="download" onClick={() => void keep(open)}>Download</Btn>}<Btn kind="quiet" className="w-away" icon="trash" onClick={() => void remove(open)}>Delete</Btn></>}><Big m={open} /></Dialog>}
    </>
  )
}
function Big({ m }: { m: Memory }) { const src = useBinaryUrl(pathOf(m), m.at); return src ? <img className="w-big" src={src} alt={`${m.title}, ${when(m.at)}`} /> : <p className="w-soft">{m.kind === 'save' ? 'This save has no picture.' : 'Loading…'}</p> }
