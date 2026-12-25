// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// WittyPlay's own world: one window with games in it and nothing of the server's pages around it. The top says who you are and
// always has the way back to the server in the same place; the dock at the foot has the sections. A game is played inside it,
// so leaving a game is back where it was started.
import { Fragment, lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { host } from '../bridge'
import { useApp, toast, type Hello } from '../host/state'
import { useConsoles } from '../pages/games/consoles'
import { GamePage } from '../pages/Games'
import type { PlayStart } from '../playStart'
import { PromptBar, useInputKind, type Prompt } from '../../prompts'
import { BatteryChips, useBatteries, useLowBatteryNotice } from '../../BatteryChips'
import { Icon } from './icons'
import { Btn, forget, Wait, WorldProvider, type At, type Place, type World as WorldState } from './kit'
import { Scene } from './Scene'
import { Home } from './pages/Home'
import { ConsolePage, Consoles } from './pages/Consoles'
import { Games, Search } from './pages/Games'
import { GameDetail } from './pages/Game'
import { PcDetail } from './pages/PcGame'
import { Help, Settings } from './pages/Settings'
import { Look } from './pages/Look'
import { Memories, Together } from './pages/Together'
import { firstFocus, focusOn, layer, useNav, type Pressed } from './nav'
import { blip } from './sounds'
import { useAppliedLook } from './look'

const Admin = lazy(() => import('./pages/Admin').then((m) => ({ default: m.Admin })))

type Part = { text: string; accent?: boolean; color?: string; gradient?: unknown }
/** A part's own colour, when the owner gave it one. */
const HEX = /^#[0-9a-f]{6}$/i
const own = (c?: string) => (c && HEX.test(c) ? { color: c } : undefined)
/** A part the owner gave a run of colours: drawn whole through the letters, or not at all if it isn't one. */
const run = (g: unknown) => {
  const { stops, angle } = (g ?? {}) as { stops?: unknown; angle?: unknown }
  if (!Array.isArray(stops) || stops.length < 2 || !stops.every((c) => typeof c === 'string' && HEX.test(c))) return undefined
  return { backgroundImage: `linear-gradient(${Number.isFinite(angle) ? Number(angle) : 90}deg, ${stops.join(', ')})`, WebkitBackgroundClip: 'text', backgroundClip: 'text', color: 'transparent', WebkitTextFillColor: 'transparent' }
}
/** The server's name as its owner coloured it, or plain. */
const serverOf = (h: Hello): { name: string; parts: Part[] } => {
  const s = h.server as { name?: string; parts?: Part[] } | undefined
  const name = s?.name || ''
  return { name, parts: s?.parts?.length ? s.parts : name ? [{ text: name }] : [] }
}

const SECTIONS: { at: At; icon: string; label: string }[] = [
  { at: 'home', icon: 'home', label: 'Home' }, { at: 'consoles', icon: 'consoles', label: 'Consoles' }, { at: 'games', icon: 'games', label: 'All games' },
  { at: 'together', icon: 'together', label: 'Together' }, { at: 'memories', icon: 'memories', label: 'Memories' },
]
/** The section a page belongs to: it is the one lit in the dock. */
const sectionOf = (trail: Place[]): At => {
  for (let i = trail.length - 1; i >= 0; i--) { const a = trail[i].at; if (SECTIONS.some((s) => s.at === a) || a === 'search' || a === 'settings') return a }
  return 'home'
}
const NAMES: Record<At, string> = { home: 'Home', consoles: 'Consoles', console: 'Console', games: 'All games', game: 'Game', together: 'Together', memories: 'Memories', search: 'Search', settings: 'Settings', look: 'How it looks', admin: 'For the administrator', help: 'Help' }

type Step = Place & { scroll?: number; focus?: string }
const startAt = (p: Record<string, unknown> | undefined): Step[] => {
  const at = String(p?.at || '') as At
  const item = Number(p?.item) || undefined
  if (item) return [{ at: 'home' }, { at: 'game', item }]
  if (at === 'console' && p?.console) return [{ at: 'home' }, { at: 'consoles' }, { at: 'console', console: String(p.console) }]
  return at in NAMES && at !== 'home' && at !== 'game' && at !== 'console' ? [{ at: 'home' }, ...(['look', 'admin', 'help'].includes(at) ? [{ at: 'settings' as At }] : []), { at }] : [{ at: 'home' }]
}

function Clock() {
  const [now, setNow] = useState(() => new Date())
  useEffect(() => { const t = window.setInterval(() => setNow(new Date()), 15000); return () => window.clearInterval(t) }, [])
  return <time className="w-clock">{now.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}</time>
}

export function World({ hello }: { hello: Hello }) {
  const { user, tv: tvFrame } = useApp()
  const look = useAppliedLook()
  const { list, error: consolesError, retry: retryConsoles } = useConsoles()
  const [trail, setTrail] = useState<Step[]>(() => startAt(hello.params))
  const [playing, setPlaying] = useState<PlayStart | null>(null)
  const [scene, setScene] = useState<{ item: number | null; console?: string }>({ item: null })
  const [full, setFull] = useState(!!document.fullscreenElement)
  const app = hello.app === 'wittyplay' || hello.platform === 'wittyplay-app'
  const page = useRef<HTMLElement>(null)
  const way = useRef<'on' | 'back'>('on')
  const input = useInputKind()
  const batteries = useBatteries()
  useLowBatteryNotice(batteries, toast)
  const place = trail[trail.length - 1]
  const tv = tvFrame || hello.device === 'tv'
  const server = useMemo(() => serverOf(hello), [hello])
  // The server's name keeps the colour its owner's app gives it, whatever the games look like.
  const accent = (hello.theme as { tokens?: Record<string, unknown> } | undefined)?.tokens?.accent
  const appAccent = accent ? { color: String(accent) } : undefined
  const lit = sectionOf(trail)

  // Where the reader stood on this page, kept for the way back.
  const marked = useCallback((t: Step[]): Step[] => {
    const key = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>('[data-key]')?.dataset.key
    return t.map((s, i) => (i === t.length - 1 ? { ...s, scroll: page.current?.scrollTop ?? 0, focus: key } : s))
  }, [])
  // In the app of its own there is nothing to leave to: Back ends at Home.
  const leave = useCallback(() => { if (!app) void host().close() }, [app])
  const go = useCallback((to: Place) => { way.current = 'on'; setTrail((t) => [...marked(t), to].slice(-24)) }, [marked])
  const section = useCallback((to: Place) => { way.current = 'on'; setTrail((t) => (to.at === 'home' ? [{ at: 'home' }] : [marked(t)[0]?.at === 'home' ? marked(t)[0] : { at: 'home' }, to])) }, [marked])
  // Back is one level up: the page before, from a section's own page to the dock, from the dock to Home, and from Home out.
  const back = useCallback(() => {
    if (look.sounds) blip('back')
    if (trail.length > 1) { way.current = 'back'; setTrail((t) => t.slice(0, -1)); return }
    const dock = document.querySelector<HTMLElement>('.w-dock [aria-current=page]')
    if (!document.activeElement?.closest('.w-dock') && dock && input.kind !== 'pointer') { focusOn(dock); return }
    leave()
  }, [trail.length, look.sounds, leave, input.kind])
  const step = useCallback((d: number) => {
    const i = SECTIONS.findIndex((s) => s.at === lit)
    section({ at: SECTIONS[(i + d + SECTIONS.length) % SECTIONS.length].at })
  }, [lit, section])
  const pressed = useCallback((b: Pressed) => {
    if (document.querySelector('[aria-modal=true]')) return
    if (b === 'lb') step(document.documentElement.dir === 'rtl' ? 1 : -1)
    else if (b === 'rb') step(document.documentElement.dir === 'rtl' ? -1 : 1)
    else if (b === 'north') section({ at: 'search' })
    else if (b === 'start') focusOn(document.querySelector<HTMLElement>('.w-dock [aria-current=page], .w-dock button'))
  }, [step, section])
  useNav(back, pressed)
  useEffect(() => host().on('back', () => {
    if (document.querySelector('.wp-root')) return false // the player's own menu takes it
    const open = layer()
    if (open && !open.classList.contains('world')) { document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); return true }
    if (trail.length > 1) { back(); return true }
    return false
  }) as (() => void) | undefined, [back, trail.length])
  useEffect(() => { const f = () => setFull(!!document.fullscreenElement); document.addEventListener('fullscreenchange', f); return () => document.removeEventListener('fullscreenchange', f) }, [])

  // A new page starts at its top, with its first thing in hand; the page gone back to stands as it was left.
  useLayoutEffect(() => {
    if (playing) return
    const p = page.current
    if (!p) return
    const { scroll = 0, focus } = trail[trail.length - 1]
    const again = way.current === 'back'
    p.scrollTop = again ? scroll : 0
    if (input.kind === 'pointer' && !again) { p.focus({ preventScroll: true }); return }
    let tries = 0, timer = 0
    const put = () => {
      if (tries && document.activeElement !== document.body && document.activeElement !== p && !document.activeElement?.closest('.w-dock') && document.activeElement?.isConnected) return
      const at = again && focus ? p.querySelector<HTMLElement>(`[data-key="${CSS.escape(focus)}"]`) : p.querySelector<HTMLElement>('[data-first]')
      if (at) { at.focus({ preventScroll: true }); if (again) p.scrollTop = scroll; focusOn(at, false); return }
      if (++tries < 40) timer = window.setTimeout(put, 80); else firstFocus()
    }
    put()
    return () => window.clearTimeout(timer)
  }, [trail.length, place.at, place.item, place.pc, place.console, playing]) // eslint-disable-line react-hooks/exhaustive-deps

  const consoles = useMemo(() => list ?? [], [list])
  const w = useMemo<WorldState>(() => ({
    place, go, section, back, leave, look, tv, app, consoles, admin: !!user?.isAdmin, name: user?.displayName || user?.name || 'You', server: server.name,
    // The app of its own plays with its own player, which is faster than a picture sent to a page.
    play: (s) => {
      if (app) {
        const params = { item: s.item, resume: !!s.resume, ...(s.slot && { slot: s.slot }), ...(s.safe && { safe: true }) }
        void host().navigate({ view: 'player', params }).catch(() => toast('That game could not be started here.'))
        return
      }
      way.current = 'back'; setTrail(marked); setPlaying(s)
    },
    consoleOf: (id) => consoles.find((c) => c.id === id), focused: scene.item, ambient: (item, console) => setScene((s) => (s.item === item && s.console === console ? s : { item, console })), say: (t) => toast(t),
  }), [place, go, section, back, leave, look, tv, app, consoles, user, server.name, marked])

  if (playing) return (
    <GamePage start={playing} onClose={() => { forget('/games'); setPlaying(null) }} onSettings={() => { setPlaying(null); go({ at: 'admin' }) }} />
  )
  const fullscreen = () => { if (document.fullscreenElement) void document.exitFullscreen(); else void document.documentElement.requestFullscreen?.().catch(() => toast('This app doesn’t give full screen here.')) }
  const crumb = trail.length > 1 && !(SECTIONS.some((s) => s.at === place.at) || place.at === 'search' || (place.at === 'settings' && !place.q)) ? trail[trail.length - 2] : null
  const crumbName = crumb && (crumb.title || (crumb.console ? w.consoleOf(crumb.console)?.short : '') || NAMES[crumb.at])
  const body = (): ReactNode => {
    switch (place.at) {
      case 'consoles': return <Consoles error={consolesError} retry={retryConsoles} known={!!list} />
      case 'console': return <ConsolePage id={place.console!} />
      case 'games': return <Games />
      case 'game': return place.pc ? <PcDetail id={place.pc} /> : <GameDetail id={place.item!} />
      case 'together': return <Together />
      case 'memories': return <Memories />
      case 'search': return <Search />
      case 'settings': return <Settings />
      case 'look': return <Look />
      case 'help': return <Help />
      case 'admin': return <Suspense fallback={<Wait />}><Admin retry={retryConsoles} /></Suspense>
      default: return <Home />
    }
  }
  const prompts: Prompt[] = [{ button: 'confirm', label: 'Choose' }, ...(app && trail.length === 1 ? [] : [{ button: 'back' as const, label: trail.length > 1 ? 'Back' : 'Leave' }]), { button: 'north', label: 'Search', key: input.kind === 'keyboard' ? '/' : undefined }, ...(input.kind === 'pad' ? [{ button: 'rb' as const, label: 'Next section' }] : [])]
  return (
    <WorldProvider value={w}>
      <div className={'world' + (tv ? ' on-tv' : '') + (app ? ' in-app' : '')}>
        <Scene look={look} item={scene.item} console={scene.console} />
        <a className="w-skip" href="#w-page" onClick={(e) => { e.preventDefault(); firstFocus() }}>Skip to the games</a>
        <header className="w-top"><div className="w-top-in">
          <button type="button" className="w-me" aria-label={`${w.name}. Your settings`} onClick={() => section({ at: 'settings' })}><span className="w-face" aria-hidden="true">{[...w.name][0]?.toUpperCase()}</span><span className="w-me-gear"><Icon name="settings" /></span><span className="w-me-words"><b dir="auto">{w.name}</b><small>WittyPlay</small></span></button>
          <span className="w-grow" />
          <BatteryChips readings={batteries} className="w-battery" />
          <Clock />
          <span className="w-top-small"><Btn kind="quiet" icon="search" label="Search" onClick={() => section({ at: 'search' })} /></span>
          <span className="w-top-more">{!tv && document.fullscreenEnabled && <Btn kind="quiet" icon="full" label={full ? 'Leave full screen' : 'Full screen'} onClick={fullscreen} />}</span>
          {app ? <button type="button" className="w-leave" onClick={() => void host().navigate({ page: 'folders' }).catch(() => {})}><Icon name="folder" /><span>Games folders</span></button>
            : <button type="button" className="w-leave" onClick={leave} aria-label={`Back to ${server.name || 'your server'}`}><Icon name="exit" /><span><i>Back to </i>{server.parts.length ? server.parts.map((p, i) => <Fragment key={i}>{p.accent ? <em style={run(p.gradient) ?? own(p.color) ?? appAccent}>{p.text}</em> : run(p.gradient) || own(p.color) ? <bdi style={run(p.gradient) ?? own(p.color)}>{p.text}</bdi> : p.text}</Fragment>) : 'your server'}</span></button>}
        </div></header>
        <main className={`w-page at-${place.at}`} id="w-page" ref={page} tabIndex={-1} key={`${place.at}-${place.pc ?? place.item ?? ''}${place.console ?? ''}${place.genre ?? ''}`} data-way={way.current} aria-label={NAMES[place.at]}>
          {crumb && <nav className="w-crumb" aria-label="Where you are"><button type="button" onClick={back}><Icon name="back" />{crumbName}</button></nav>}
          {body()}
        </main>
        <footer className="w-foot">
          <nav className="w-dock" aria-label="Sections">
            {SECTIONS.map((s) => <button key={s.at} type="button" aria-label={s.label} aria-current={lit === s.at ? 'page' : undefined} onClick={() => section({ at: s.at })}><Icon name={s.icon} /><span>{s.label}</span></button>)}
            <i aria-hidden="true" />
            {[{ at: 'search' as At, icon: 'search', label: 'Search' }, { at: 'settings' as At, icon: 'settings', label: 'Settings' }].map((s) => <button key={s.at} type="button" className="w-dock-wide" aria-label={s.label} aria-current={lit === s.at ? 'page' : undefined} onClick={() => section({ at: s.at })}><Icon name={s.icon} /><span>{s.label}</span></button>)}
          </nav>
          <PromptBar className="w-prompts" items={prompts} />
        </footer>
      </div>
    </WorldProvider>
  )
}
