// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Who is in the game being played: which player each is, asking a friend in, and the code for
// another device. Only the person who started the game changes it; anyone who joined may leave.
import { useCallback, useEffect, useState } from 'react'
import { JoinCode } from './JoinCode'

type Request = <T>(method: string, path: string, body?: unknown) => Promise<T>
type Seats = { host: { name: string; device?: string; seat?: number }; seats: { userId: number; name: string; seat: number }[] }
type Friend = { id: number; name: string; state: string }

const PLAYERS = [0, 1, 2, 3, 4, 5, 6, 7]
export const seatWords = (seat: number) => (seat < 0 ? 'Watching' : `Player ${seat + 1}`)

export function Players({ request, sid, joined, me, say }: { request: Request; sid: string; joined: boolean; me: string; say: (words: string) => void }) {
  const [seats, setSeats] = useState<Seats | null>(null)
  const [friends, setFriends] = useState<Friend[]>([])
  const [asked, setAsked] = useState<number[]>([])
  const at = `/modules/wittyplay/play/${sid}`
  const read = useCallback(() => request<Seats>('GET', `${at}/seats`).then(setSeats, () => {}), [request, at])
  useEffect(() => {
    void read()
    const t = window.setInterval(() => void read(), 3000)
    return () => window.clearInterval(t)
  }, [read])
  useEffect(() => {
    if (!joined) void request<Friend[]>('GET', '/modules/wittyplay/games/online/friends').then((f) => setFriends(f.filter((x) => x.state !== 'offline')), () => {})
  }, [request, joined])
  const move = (user: number | 'me', seat: number) => void request<Seats>('PUT', `${at}/seats/${user}`, { seat }).then(() => read(), (e) => say(e?.message || 'That seat could not be changed'))
  const remove = (user: number | 'me') => void request('DELETE', `${at}/seats/${user}`).then(() => read(), (e) => say(e?.message || 'That could not be done'))
  const invite = (f: Friend) => void request('POST', `/modules/wittyplay/games/online/friends/${f.id}/invite`, {}).then(() => { setAsked((a) => [...a, f.id]); say(`${f.name} is asked to play`) }, (e) => say(e?.message || 'The invitation could not be sent'))
  const here = new Set(seats?.seats.map((s) => s.userId))
  const ask = friends.filter((f) => !here.has(f.id))
  const pick = (user: number | 'me', seat: number, label: string) => (
    <label><span className="wp-sr">{label}</span>
      <select value={seat} onChange={(e) => move(user, Number(e.target.value))}>
        {PLAYERS.map((p) => <option key={p} value={p}>Player {p + 1}</option>)}
        <option value={-1}>Watching</option>
      </select></label>
  )
  return (
    <section className="wps-players" aria-label="Players">
      <h2>Who is playing</h2>
      <ul>
        <li>
          <b>{seatWords(seats?.host.seat ?? 0)}</b><span dir="auto">{seats?.host.name || (joined ? '' : me)}</span><small>Started the game</small>
          {joined ? null : pick('me', seats?.host.seat ?? 0, 'Your seat')}
        </li>
        {seats?.seats.map((s) => (
          <li key={s.userId}>
            <b>{seatWords(s.seat)}</b><span dir="auto">{s.name}</span>
            {joined ? null : <>
              {pick(s.userId, s.seat, `Seat of ${s.name}`)}
              <button type="button" className="wp-btn" onClick={() => remove(s.userId)}>Remove</button>
            </>}
          </li>
        ))}
      </ul>
      <p className="wp-muted">Another controller on this device joins when you press a button on it, and may be put down at any time: the game goes on.</p>
      {joined && <button type="button" className="wp-btn" onClick={() => remove('me')}>Give up my seat</button>}
      {!joined && ask.length > 0 && <>
        <h3>Ask a friend</h3>
        <div className="wps-friends">{ask.map((f) => <button key={f.id} type="button" className="wp-btn" disabled={asked.includes(f.id)} onClick={() => invite(f)}>{asked.includes(f.id) ? `${f.name} is asked` : f.name}</button>)}</div>
      </>}
      {!joined && <JoinCode get={() => request<{ code: string }>('POST', `${at}/invite`)} />}
    </section>
  )
}
