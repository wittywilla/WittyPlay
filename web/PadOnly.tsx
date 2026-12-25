// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// This screen as a controller and nothing else: the console's own pad over the whole of it, which player it is, and
// the way out. The picture is on the television; none is asked for here (padLink.ts).
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { ControlsData, Layout } from './consoles'
import { deviceId, InputManager } from './input'
import { padLink, type PadLink } from './padLink'
import type { PlayHost, SessionInfo } from './Player'
import { TouchControls, useShape } from './TouchControls'
import { boxOf, layoutFor, unitOf } from './touch'
import './play.css'

const RETRIES = 8

/** Held upright with no picture to leave room for, the two hands' halves of the pad get a band each, one above
 *  the other, and grow to fill it: shoulders stay on top, Start and Select at the bottom. */
function upright(data: ControlsData, w: number, h: number): ControlsData {
  const layout = layoutFor(data, 'phone-portrait'), unit = unitOf({ w, h }), out: Layout = {}
  const shown = data.controls.filter((c) => layout[c.key] && !layout[c.key].hidden)
  // Shoulders and the small buttons keep their own rows (L1 above L2), at the top and at the bottom.
  const rows = (kind: string) => [...new Set(shown.filter((c) => c.kind === kind).map((c) => Math.round(layout[c.key].y * 50)))].sort((a, b) => a - b)
  const upper = rows('shoulder'), lower = rows('meta')
  for (const c of shown) if (c.kind === 'shoulder' || c.kind === 'meta') {
    const list = c.kind === 'shoulder' ? upper : lower, n = list.indexOf(Math.round(layout[c.key].y * 50))
    out[c.key] = { ...layout[c.key], y: (c.kind === 'shoulder' ? 34 + n * 58 : h - 34 - (list.length - 1 - n) * 58) / h }
  }
  const first = (68 + Math.max(upper.length - 1, 0) * 58) / h, last = 1 - (68 + Math.max(lower.length - 1, 0) * 58) / h, mid = (first + last) / 2
  for (const [left, top, bottom] of [[true, first, mid], [false, mid, last]] as const) {
    const group = shown.filter((c) => c.kind !== 'shoulder' && c.kind !== 'meta' && (layout[c.key].x < 0.5) === left)
    if (!group.length) continue
    const boxes = group.map((c) => { const s = layout[c.key], b = boxOf(c, s.size, unit); return { x: s.x * w - b.w / 2, y: s.y * h - b.h / 2, r: s.x * w + b.w / 2, b: s.y * h + b.h / 2 } })
    const x0 = Math.min(...boxes.map((b) => b.x)), y0 = Math.min(...boxes.map((b) => b.y))
    const gw = Math.max(...boxes.map((b) => b.r)) - x0, gh = Math.max(...boxes.map((b) => b.b)) - y0
    const k = Math.min((w * 0.7) / gw, ((bottom - top) * h) / gh, 2)
    const atX = left ? w * 0.05 : w * 0.95 - gw * k, atY = ((top + bottom) / 2) * h - (gh * k) / 2
    for (const c of group) { const s = layout[c.key]; out[c.key] = { ...s, x: (atX + (s.x * w - x0) * k) / w, y: (atY + (s.y * h - y0) * k) / h, size: s.size * k } }
  }
  for (const key of Object.keys(out)) out[key].opacity = 1
  return { ...data, defaults: { ...data.defaults, touch: { ...data.defaults.touch, portrait: { ...layout, ...out } } } }
}

export default function PadOnly({ host, onPicture }: { host: PlayHost; onPicture: () => void }) {
  const [controls, setControls] = useState<ControlsData | null>(null)
  const [problem, setProblem] = useState<'' | 'ended' | 'lost'>('')
  const [connected, setConnected] = useState(false)
  // The player this device holds, from 0; -1 when every one is taken, null until the server has said.
  const [port, setPort] = useState<number | null>(null)
  const [run, setRun] = useState(0)
  // There was no player free when this device arrived: it may take over the first.
  const [full, setFull] = useState(false)
  const linkRef = useRef<PadLink | null>(null)
  const inputRef = useRef<InputManager | null>(null)
  const session = useRef('')
  const keepSeat = useRef(false)
  const shape = useShape(false)
  const hostRef = useRef(host)
  hostRef.current = host
  const field = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState({ w: 0, h: 0 })
  useEffect(() => {
    const el = field.current!
    const ro = new ResizeObserver(() => setSize({ w: el.clientWidth, h: el.clientHeight }))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  // A layout the person made themselves stays as they made it; one kept unchanged counts as the console's own.
  const own = !!controls && Object.entries(controls.saved.layouts[shape]?.controls || {}).some(([key, s]) => { const d = controls.defaults.touch.portrait[key]; return !d || Math.abs(d.x - s.x) + Math.abs(d.y - s.y) + Math.abs(d.size - s.size) > 0.005 })
  const pad = useMemo(() => {
    if (!controls || shape !== 'phone-portrait' || own || !size.h) return controls
    const fresh = { ...controls, saved: { ...controls.saved, layouts: {} } }
    return upright(fresh, size.w, size.h)
  }, [controls, shape, own, size])

  useEffect(() => {
    let off = false, link: PadLink | null = null, retry = 0, tries = 0, asked = false, held = false, players = 8
    // The player to ask for, sent once the link is there to send it.
    let want: number | null = null
    const claim = () => { if (link && want !== null) { link.control({ type: 'seats', ports: [want] }); want = null } }
    const host = hostRef.current
    setProblem(''); setConnected(false)
    const fail = (status?: number) => {
      if (off) return
      setConnected(false)
      if (status === 404) setProblem('ended')
      else if (++tries > RETRIES) setProblem('lost')
      else retry = window.setTimeout(() => void connect(), tries * 1000)
    }
    const hold = (p: number) => {
      const input = inputRef.current!
      input.setTouchPort(Math.max(p, 0))
      input.setKeyboardPort(Math.max(p, 0))
      held = true
      setFull(false)
      setPort(p)
    }
    const connect = async () => {
      link?.close()
      asked = false
      held = false
      link = null
      try {
        link = await padLink({
          stream: (hello, sdp) => host.stream(session.current, hello, sdp),
          openSocket: () => host.openStream(session.current),
          hello: () => ({ v: 2, app: 'WittyPlay web', device: deviceId(), seats: [] }),
        }, (e) => {
          if (off) return
          if (e.ports) players = Math.min(players, e.ports)
          if (e.type === 'ended' || e.type === 'shutdown') { off = true; link?.close(); setProblem('ended') }
          else if (e.type === 'rumble') inputRef.current?.rumble(e.port || 0, e.strength || 0, e.effect || 0, e.ms || 0)
          else if (e.seats) {
            const mine = e.seats.find((s) => s.you)
            if (mine) hold(mine.port)
            else if (held) setPort(-1)
            else if (!asked) {
              // Nobody has given this device a player (it is signed in as whoever started the game): the first one free.
              // Someone who joined has theirs from the server, which ignores this.
              asked = true
              const taken = new Set(e.seats.map((s) => s.port))
              const free = [0, 1, 2, 3, 4, 5, 6, 7].find((p) => !taken.has(p))
              if (free !== undefined && free < players) { want = free; claim() }
              else { setFull(true); setPort(-1) }
            }
          }
        }, () => fail())
        if (off) { link.close(); return }
        linkRef.current = link
        claim()
        tries = 0
        inputRef.current?.setSender((msg) => link?.send(msg))
        setConnected(true)
      } catch (e: any) { fail(e?.status) }
    }
    void (async () => {
      try {
        const [c, known] = await Promise.all([host.controls(deviceId()), host.controllers().catch(() => ({ layouts: {}, pads: [] }))])
        const s: SessionInfo = await host.start(false, false)
        if (off) return
        session.current = s.id
        const input = new InputManager(c, known, host.itemId)
        inputRef.current = input
        input.start()
        setControls(c)
        // A console for one has no second player to hand out, whatever the connection could carry.
        players = (await host.request<{ players?: number }>('GET', `/modules/wittyplay/play/${s.id}/seats`).catch(() => null))?.players || players
        await connect()
      } catch (e: any) { fail(e?.status) }
    })()
    // The screen stays awake while it is being played on.
    let lock: any
    const wake = () => { if (!document.hidden) void (navigator as any).wakeLock?.request('screen').then((l: any) => { lock = l }, () => {}) }
    wake()
    document.addEventListener('visibilitychange', wake)
    return () => {
      off = true
      window.clearTimeout(retry)
      document.removeEventListener('visibilitychange', wake)
      void lock?.release?.().catch?.(() => {})
      inputRef.current?.stop()
      inputRef.current = null
      link?.close()
      if (session.current && !keepSeat.current) void host.stop(session.current, false).catch(() => {})
    }
  }, [run])

  const leave = useCallback(() => hostRef.current.close(), [])
  const onMask = useCallback((m: number) => inputRef.current?.setTouch(m), [])
  const onStick = useCallback((x: number, y: number) => inputRef.current?.setTouchStick(x, y), [])
  const player = port === null || port < 0 ? '' : `Player ${port + 1}`
  const words = useMemo(() => (problem === 'ended' ? 'The game has ended.' : problem === 'lost' ? 'This phone lost the game. Check that it is on the same network.' : !connected ? 'Connecting…' : port === -1 ? (full ? 'Player 1 is taken. Take over?' : 'You are watching. Whoever started the game chooses the players.') : ''), [problem, connected, port, full])

  return (
    <div className="wp-root wp-padonly wp-with-touch">
      <header>
        <div role="status"><b>{player || 'Controller'}</b><small dir="auto">{host.title}</small></div>
        <button type="button" className="wp-btn" onClick={leave}>Leave</button>
      </header>
      <div ref={field} className="wp-padonly-field">
        {pad && !words && <TouchControls data={pad} shape={shape} onMask={onMask} onStick={onStick} />}
        {words && (
          <div className="wp-padonly-words" role="alert">
            <p>{words}</p>
            {problem === 'lost' && <button type="button" className="wp-btn primary" onClick={() => setRun((n) => n + 1)}>Try again</button>}
            {!problem && connected && port === -1 && full && <button type="button" className="wp-btn primary" onClick={() => linkRef.current?.control({ type: 'seats', ports: [0], take: true })}>Take over</button>}
            {!problem && connected && port === -1 && <button type="button" className={'wp-btn' + (full ? '' : ' primary')} onClick={() => { keepSeat.current = true; onPicture() }}>Watch the picture</button>}
          </div>
        )}
      </div>
    </div>
  )
}
