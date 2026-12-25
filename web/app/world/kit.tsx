// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What every page of the world is made of: where you are, asking for data, a game's picture, rows, and what a page says
// while it waits, when there is nothing, and when something went wrong.
import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react'
import { api } from '../api'
import { host } from '../bridge'
import type { Item } from '../host/api'
import type { GameConsole } from '../gameTypes'
import { itemImage } from '../pictures'
import type { PlayStart } from '../playStart'
import { ago } from '../../words'
import { ConsoleArt, Shell, colours } from './art'
import { Icon } from './icons'
import { blip } from './sounds'
import { type Look, lookNow, still } from './look'
import { playPc, usePcCover, type PcGame } from './pc'
import { StarterGames } from './starter'

export type At = 'home' | 'consoles' | 'console' | 'games' | 'game' | 'together' | 'memories' | 'search' | 'settings' | 'look' | 'admin' | 'help'
export type Place = { at: At; pc?: string; console?: string; item?: number; genre?: string; sort?: string; title?: string; q?: string }
export type Game = Item & { favourite?: boolean; plays?: number; lastPlayed?: number; pc?: PcGame }
export type SaveSlot = { slot: number; updatedAt: number; size: number; hasThumb: boolean; core?: string; name?: string; kind?: 'battery' }
export type HomeData = {
  hero: Game[]; continue: { item: Game; plays: number; lastPlayed: number; save?: { slot: number; updatedAt: number; hasThumb: boolean } }[]
  recent: Game[]; favourites: Game[]; mostPlayed: Game[]; shelves: { kind: 'genre' | 'series'; name: string; count: number; items: Game[] }[]
}
export type World = {
  place: Place; go: (to: Place) => void; section: (to: Place) => void; back: () => void; leave: () => void; play: (s: PlayStart) => void
  look: Look; admin: boolean; name: string; server: string; app: boolean; tv: boolean; consoles: GameConsole[]; consoleOf: (id?: string) => GameConsole | undefined
  focused: number | null; ambient: (item: number | null, console?: string) => void; say: (t: string) => void
}
const Ctx = createContext<World>(null!)
export const WorldProvider = Ctx.Provider
export const useWorld = () => useContext(Ctx)

export const M = '/modules/wittyplay'
export const when = (sec: number) => ago(sec)
export const count = (n: number, one: string, many = one + 's') => `${n.toLocaleString()} ${n === 1 ? one : many}`

// ---- asking: what was answered last is shown at once, and asked again behind it ----
const kept = new Map<string, unknown>()
/** Forgets what was answered for the paths that begin so: something changed there. */
export const forget = (prefix = '') => { for (const k of [...kept.keys()]) if (k.startsWith(prefix)) kept.delete(k) }
export type Asked<T> = { data: T | undefined; error: string; retry: () => void; set: (v: T) => void }
export function useAsk<T>(path: string | null): Asked<T> {
  const [, draw] = useState(0)
  const [error, setError] = useState('')
  const [n, setN] = useState(0)
  useEffect(() => {
    let live = true
    setError('')
    if (path === null) return
    api.get<T>(M + path).then((v) => { if (JSON.stringify(kept.get(path)) !== JSON.stringify(v)) kept.set(path, v); if (live) draw((x) => x + 1) }, (e) => { if (live && kept.get(path) === undefined) setError(e?.message || 'The server didn’t say why.') })
    return () => { live = false }
  }, [path, n])
  return {
    data: path === null ? undefined : (kept.get(path) as T | undefined), error,
    retry: useCallback(() => setN((x) => x + 1), []), set: useCallback((v: T) => { if (path !== null) kept.set(path, v); draw((x) => x + 1) }, [path]),
  }
}

/** An item's picture, asked for once what shows it comes near the screen. */
export function usePicture(item: number | undefined, kind: 'poster' | 'backdrop' = 'poster', width = 480, lazily = false): [string, (e: Element | null) => void] {
  const [url, setUrl] = useState('')
  const [near, setNear] = useState(!lazily)
  const watch = useRef<IntersectionObserver | null>(null)
  const ref = useCallback((e: Element | null) => {
    watch.current?.disconnect()
    if (!e || !lazily) return
    watch.current = new IntersectionObserver((l) => { if (l.some((x) => x.isIntersecting)) { setNear(true); watch.current?.disconnect() } }, { rootMargin: '400px' })
    watch.current.observe(e)
  }, [lazily])
  useEffect(() => {
    let live = true
    setUrl('')
    if (item && near) itemImage(item, kind, width).then((u) => { if (live) setUrl(u) }, () => {})
    return () => { live = false }
  }, [item, kind, width, near])
  return [url, ref]
}

// ---- parts ----
type BtnProps = { icon?: string; children?: ReactNode; onClick?: () => void; kind?: 'main' | 'soft' | 'quiet' | 'danger'; big?: boolean; first?: boolean; disabled?: boolean; busy?: boolean; label?: string; pressed?: boolean; id?: string; className?: string }
export function Btn({ icon, children, onClick, kind = 'soft', big, first, disabled, busy, label, pressed, id, className }: BtnProps) {
  return (
    <button type="button" className={`w-btn ${kind}${big ? ' big' : ''}${children ? '' : ' only'}${className ? ' ' + className : ''}`} data-first={first || undefined} data-key={id} disabled={disabled} aria-busy={busy || undefined} aria-label={label} title={children ? undefined : label} aria-pressed={pressed}
      onClick={() => { if (busy) return; if (lookNow().sounds) blip('ok'); onClick?.() }}>
      {busy ? <span className="w-spin" /> : icon && <Icon name={icon} />}{children !== undefined && <span>{children}</span>}
    </button>
  )
}

export function GameTile({ g, sub, first, list, onPlay }: { g: Game; sub?: string; first?: boolean; list?: boolean; onPlay?: boolean }) {
  const w = useWorld()
  const c = w.consoleOf(g.console)
  const [art, ref] = usePicture(g.pc ? undefined : g.id, 'poster', w.look.size === 'l' ? 640 : 480, true)
  const pcArt = usePcCover(g.pc)
  const short = c?.short ?? (g.console || '').toUpperCase()
  return (
    <button ref={ref} type="button" className={list ? 'w-line' : 'w-tile'} data-first={first || undefined} data-key={keyOf(g)} onFocus={() => w.ambient(g.pc ? null : g.id, g.console)}
      onClick={() => { if (w.look.sounds) blip('ok'); if (onPlay) playGame(w, g); else w.go(placeOf(g)) }}>
      <Shell console={g.console || ''} media={g.pc ? 'disc' : c?.media} style={w.look.pictures} mark={g.title} src={g.pc ? pcArt : art} short={short} />
      <span className="w-tile-words"><b dir="auto">{g.title}</b><small>{sub ?? (g.pc ? onPc(g.pc) : [short, g.year].filter(Boolean).join(' · '))}</small></span>
      {list && <span className="w-line-end">{g.genres?.slice(0, 2).join(', ')}</span>}
      {!list && !stuckIn(w.consoles) && c && stateOf(c).tone !== 'ok' && <span className="w-need quiet" role="img" aria-label="Not ready"><Icon name={signOf(stateOf(c))} /></span>}
      {!list && !g.pc && !!g.plays && !(c && stateOf(c).tone !== 'ok') && <span className="w-ribbon">In progress</span>}
      {g.favourite && <span className="w-fav" role="img" aria-label="Favorite"><Icon name="heart-on" /></span>}
    </button>
  )
}

export const keyOf = (g: Game) => (g.pc ? `p${g.pc.key}` : `g${g.id}`)
/** Where a game's own page is. */
export const placeOf = (g: Game): Place => (g.pc ? { at: 'game', pc: g.pc.key, title: g.title } : { at: 'game', item: g.id, title: g.title })
export const playGame = (w: World, g: Game) => (g.pc ? playPc(g.pc) : w.play({ item: g.id, resume: true }))
export const onPc = (g: PcGame) => (g.running ? `Running on ${g.pc}` : `On ${g.pc}`)

/** Whether nothing here can be played yet: then it is said once at the top, not stamped on every game. */
export const stuckIn = (consoles: GameConsole[]) => consoles.some((c) => c.totalGames) && !consoles.some((c) => c.totalGames && stateOf(c).tone === 'ok')

/** A game of a well-known kind is suggested before the rest, and a tool to test a television with last. */
export const inviting = <T extends { genres?: string[] }>(games: T[]) => {
  const rank = (g: T) => { const k = String(g.genres); return /utility|demo|test/i.test(k) ? 2 : /platform|puzzle|action|adventure|racing|sports|shoot|arcade|fighting|role|strategy|board|card/i.test(k) ? 0 : 1 }
  return [...games].sort((a, b) => rank(a) - rank(b))
}

/** What a console can do right now, in a word, and whether something is needed first. */
export function stateOf(c: GameConsole): { word: string; tone: 'ok' | 'warn' | 'off'; need?: 'core' | 'bios' | 'emulator' | 'gpu' } {
  if (c.biosMissing || (!c.ready && c.capabilities?.media.bios === 'required' && !!c.installed?.length)) return { word: 'Needs a file', tone: 'warn', need: 'bios' }
  if (c.ready) return { word: 'Ready', tone: 'ok' }
  if (c.reason === 'gpu') return { word: 'Needs a graphics card', tone: 'off', need: 'gpu' }
  if (c.reason === 'emulator') return { word: 'Needs setting up', tone: 'warn', need: 'emulator' }
  if (c.reason === 'unavailable' || c.unavailable) return { word: 'Can’t play here', tone: 'off' }
  return { word: 'Needs a download', tone: 'warn', need: 'core' }
}
/** One line for all the games that wait for a download, with one button: better than a warning on every card. */
export function Waiting() {
  const w = useWorld()
  const waiting = w.consoles.filter((c) => c.totalGames && stateOf(c).need === 'core').sort((a, b) => (b.totalGames ?? 0) - (a.totalGames ?? 0))
  const n = waiting.reduce((sum, c) => sum + (c.totalGames ?? 0), 0)
  if (!n || stuckIn(w.consoles)) return null
  return <section className="w-fix" data-block><Icon name="download" /><div><b>{n === 1 ? '1 game needs a small download' : `${n} games need a small download`}</b></div><Btn id="waiting-setup" kind="soft" onClick={() => w.go({ at: 'console', console: waiting[0].id, title: waiting[0].name })}>{w.admin ? 'Set up' : 'What is missing'}</Btn></section>
}
/** The name people say: the whole one where it is short, else the letters everybody knows it by. */
export const nameOf = (c: GameConsole) => (c.name.length <= 18 ? c.name : c.short)
/** What can be played now comes first, in the order it had, so nobody's first game is one that can't start. */
export const readyFirst = (l: Game[], of: (id?: string) => GameConsole | undefined) => { const ok = (g: Game) => { const c = of(g.console); return !c || stateOf(c).tone === 'ok' }; return [...l.filter(ok), ...l.filter((g) => !ok(g))] }
export const signOf = (s: { tone: string; need?: string }) => (s.tone === 'ok' ? 'check' : s.need === 'core' ? 'download' : s.tone === 'off' ? 'close' : 'info')
export const years = (c: GameConsole) => (c.launched ? `${c.launched}${c.ended ? `–${c.ended}` : ''}` : '')

export function ConsoleTile({ c, first, small }: { c: GameConsole; first?: boolean; small?: boolean }) {
  const w = useWorld()
  const s = stateOf(c)
  const n = c.totalGames ?? 0
  return (
    <button type="button" className={'w-console' + (small ? ' small' : '')} style={colours(c.id)} data-first={first || undefined} data-key={`c${c.id}`} onFocus={() => w.ambient(null, c.id)}
      onClick={() => { if (w.look.sounds) blip('ok'); w.go({ at: 'console', console: c.id, title: c.name }) }}>
      <ConsoleArt c={c} />
      <span className="w-console-words"><b>{nameOf(c)}</b><small>{[n ? count(n, 'game') : 'No games yet', small ? '' : years(c)].filter(Boolean).join(' · ')}</small></span>
      {!(small && s.tone === 'ok') && <span className={`w-state ${s.tone}`}><Icon name={signOf(s)} />{small ? 'Not ready' : s.word}</span>}
    </button>
  )
}

/** A row that goes sideways, with buttons for a mouse at its ends. */
export function Row({ title, all, children, kind = '' }: { title: string; all?: { label: string; go: () => void }; children: ReactNode; kind?: string }) {
  const box = useRef<HTMLDivElement>(null)
  const [ends, setEnds] = useState([true, true])
  const see = useCallback(() => { const b = box.current; if (b) { const x = Math.abs(b.scrollLeft); setEnds((o) => { const n = [x < 8, x + b.clientWidth > b.scrollWidth - 8]; return n[0] === o[0] && n[1] === o[1] ? o : n }) } }, [])
  useEffect(() => { see(); const o = new ResizeObserver(see); if (box.current) o.observe(box.current); return () => o.disconnect() }, [see, children])
  const turn = (d: number) => { const b = box.current; if (b) b.scrollBy({ left: d * b.clientWidth * 0.8 * (getComputedStyle(b).direction === 'rtl' ? -1 : 1), behavior: still() ? 'instant' : 'smooth' }) }
  return (
    <section className={'w-row ' + kind} data-block>
      <header><h2>{title}</h2>{all && <button type="button" className="w-more" tabIndex={-1} data-key={'all' + title} onClick={all.go}>{all.label}<Icon name="next" /></button>}
        {!(ends[0] && ends[1]) && <span className="w-turn" aria-hidden="true"><button type="button" tabIndex={-1} disabled={ends[0]} onClick={() => turn(-1)}><Icon name="prev" /></button><button type="button" tabIndex={-1} disabled={ends[1]} onClick={() => turn(1)}><Icon name="next" /></button></span>}</header>
      <div className="w-row-box" ref={box} data-scrolls onScroll={see}>{children}{all && <button type="button" className={kind === 'consoles' ? 'w-last console' : 'w-last'} data-key={'end' + title} onClick={all.go}><span><Icon name="next" /><b>{all.label}</b></span></button>}</div>
    </section>
  )
}

export const Wait = ({ what = 'Loading' }: { what?: string }) => <div className="w-wait" role="status"><span className="w-spin" /><span>{what}…</span></div>
export const WaitRow = ({ n = 7 }: { n?: number }) => <div className="w-row-box w-ghosts" role="status" aria-label="Loading">{Array.from({ length: n }, (_, i) => <span key={i} className="w-ghost" />)}</div>
export function Empty({ art, title, text, extra, children }: { art?: ReactNode; title: string; text: string; extra?: ReactNode; children?: ReactNode }) {
  return <div className="w-empty">{art ?? <ConsoleArt c={{ id: 'gb', media: 'pocket' }} />}<h2>{title}</h2><p>{text}</p>{extra}{children && <div className="w-acts">{children}</div>}</div>
}
/** A server without any game: what brings some, and the way there for who may. */
export function NoGames() {
  const w = useWorld()
  const server = w.server || 'your server'
  const steps = w.app
    ? ['Put your game files in one folder. Zipped files work too.', 'Choose that folder here.', 'Your games appear by themselves, ready to play.']
    : w.admin ? ['Put your game files in a folder on the computer that runs ' + server + '. Zipped files work too.', 'Add that folder as a games library.', 'Come back here. WittyPlay sorts them by console and offers the free players they need.']
    : null
  return (
    <div className="w-alone"><Empty title="No games here yet" text={steps ? 'Three steps to your first game:' : `Ask the person who runs ${w.server || 'this server'} to add some. They appear here by themselves.`} extra={steps && <ol className="w-steps">{steps.map((t) => <li key={t}>{t}</li>)}</ol>}>
      {!w.app && w.admin && <StarterGames added={false} />}
      {w.app ? <Btn kind="main" first icon="folder" onClick={() => void host().navigate({ page: 'folders' }).catch(() => w.say('That page could not be opened here.'))}>Choose a folder</Btn>
        : w.admin ? <Btn kind="main" first icon="folder" onClick={() => void host().navigate({ page: 'app:libraries' }).catch(() => w.say(`Open Settings, then Libraries, in ${server}.`))}>Add a games folder</Btn>
        : <Btn kind="main" first icon="exit" onClick={w.leave}>{`Back to ${server}`}</Btn>}
    </Empty></div>
  )
}

/** What went wrong, in plain words, with a way on. */
export function Failed({ what, why, retry }: { what: string; why?: string; retry: () => void }) {
  return <div className="w-empty" role="alert"><ConsoleArt c={{ id: 'ps1', media: 'disc' }} /><h2>{what} didn’t arrive</h2><p>{/network|reach|fetch|timed? ?out/i.test(why || '') ? 'The server can’t be reached right now. Look if it is on, and try again.' : 'The server gave no answer that can be shown. Trying again often helps.'}</p><div className="w-acts"><Btn kind="main" first onClick={retry}>Try again</Btn></div></div>
}
export function Head({ title, sub, children }: { title: string; sub?: ReactNode; children?: ReactNode }) {
  return <header className="w-head"><div><h1 dir="auto">{title}</h1>{sub && <p>{sub}</p>}</div>{children && <div className="w-acts">{children}</div>}</header>
}
/** One of a few choices, side by side. */
export function Pick<T extends string>({ label, value, options, onChange, hidden }: { label: string; value: T; options: { value: T; label: string }[]; onChange: (v: T) => void; hidden?: boolean }) {
  return (
    <div className="w-pick"><span className={hidden ? 'sr-only' : 'w-pick-label'}>{label}</span>
      <div role="group" aria-label={label}>{options.map((o) => <button key={o.value} type="button" data-key={`${label}-${o.value}`} aria-pressed={o.value === value} onClick={() => onChange(o.value)}>{o.label}</button>)}</div></div>
  )
}
export function OnOff({ label, help, on, onChange, disabled }: { label: string; help?: string; on: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  return <button type="button" className="w-onoff" role="switch" aria-checked={on} disabled={disabled} data-key={'sw' + label} onClick={() => onChange(!on)}><span><b>{label}</b>{help && <small>{help}</small>}</span><i aria-hidden="true" /></button>
}
/** One line that opens something. */
export function Go({ icon, title, text, onClick, first, end, id }: { icon: string; title: string; text?: ReactNode; onClick: () => void; first?: boolean; end?: ReactNode; id?: string }) {
  return <button type="button" className="w-go" data-first={first || undefined} data-key={id ?? 'go' + title} onClick={onClick}><Icon name={icon} /><span><b dir="auto">{title}</b>{text && <small>{text}</small>}</span>{end ?? <Icon name="next" />}</button>
}
