// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Many games at once: a cover flow, a shelf, a grid or a list, in three sizes, asked for a page at a time so a very large
// collection opens as fast as a small one. And looking for one by name.
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { colours } from '../art'
import { api } from '../../api'
import { useUserPref } from '../../host/ui/userPrefs'
import { Sheet } from '../../host/ui/Overlay'
import { Shell } from '../art'
import { Icon } from '../icons'
import { stuckIn, Waiting, Btn, count, Empty, Failed, GameTile, Head, keyOf, M, NoGames, onPc, Pick, placeOf, playGame, readyFirst, useAsk, usePicture, useWorld, Wait, WaitRow, type Game, type HomeData } from '../kit'
import { StarterGames } from '../starter'
import { byTitle, usePcCover, usePcGames } from '../pc'
import { useLook, type Look } from '../look'

type Page = { items: Game[]; total: number }
const SORTS = [{ value: 'title', label: 'A to Z' }, { value: 'added', label: 'Recently added' }, { value: 'played', label: 'Last played' }, { value: 'released', label: 'Year' }]
const STEP = 60

/** The games of a question, a page after another as they are asked for. */
function useGames(query: string) {
  const first = useAsk<Page>(`/games?${query}&limit=${STEP}&offset=0`)
  const [more, setMore] = useState<Game[]>([])
  const busy = useRef(false)
  useEffect(() => { setMore([]); busy.current = false }, [query])
  const items = useMemo(() => [...(first.data?.items ?? []), ...more], [first.data, more])
  const total = first.data?.total ?? 0
  const next = () => {
    if (busy.current || items.length >= total) return
    busy.current = true
    api.get<Page>(`${M}/games?${query}&limit=${STEP}&offset=${items.length}`).then((p) => setMore((m) => [...m, ...p.items]), () => {}).finally(() => { busy.current = false })
  }
  return { items, total, next, waiting: !first.data && !first.error, error: first.error, retry: first.retry }
}

function Foot({ on, next }: { on: boolean; next: () => void }) {
  const at = useRef<HTMLDivElement>(null)
  const latest = useRef(next)
  latest.current = next
  useEffect(() => {
    if (!at.current || !on) return
    const o = new IntersectionObserver((l) => { if (l.some((e) => e.isIntersecting)) latest.current() }, { rootMargin: '900px' })
    o.observe(at.current)
    return () => o.disconnect()
  }, [on])
  return on ? <div ref={at} className="w-wait"><span className="w-spin" /></div> : null
}

/** Covers in a half circle, the one in the middle in front. Only the few beside it are drawn. */
function Flow({ items, total, next }: { items: Game[]; total: number; next: () => void }) {
  const w = useWorld()
  const [at, setAt] = useState(0)
  const n = Math.min(at, items.length - 1)
  const g = items[n]
  const from = useRef<number | null>(null)
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => { if (n > items.length - 12) next(); if (g) w.ambient(g.pc ? null : g.id, g.console) }, [n, items.length]) // eslint-disable-line react-hooks/exhaustive-deps
  const move = (d: number) => setAt(Math.max(0, Math.min(items.length - 1, n + d)))
  const rtl = document.documentElement.dir === 'rtl' ? -1 : 1
  // The wheel turns it; the page doesn't move meanwhile.
  useEffect(() => {
    const e = box.current
    let sum = 0
    const wheel = (v: WheelEvent) => { if (Math.abs(v.deltaX) <= Math.abs(v.deltaY)) return; v.preventDefault(); sum += v.deltaX; if (Math.abs(sum) > 60) { setAt((x) => Math.max(0, Math.min(items.length - 1, x + Math.sign(sum)))); sum = 0 } }
    e?.addEventListener('wheel', wheel, { passive: false })
    return () => e?.removeEventListener('wheel', wheel)
  }, [items.length])
  if (!g) return null
  return (
    <div className="w-flow" ref={box} data-block onPointerDown={(e) => { from.current = e.clientX }} onPointerMove={(e) => { if (from.current === null || !e.buttons) return; const d = e.clientX - from.current; if (Math.abs(d) > 90) { move(-Math.sign(d) * rtl); from.current = e.clientX } }} onPointerUp={() => { from.current = null }}>
      <div className="w-flow-stage" role="listbox" aria-label="Games" tabIndex={0} data-first data-key="flow" aria-activedescendant={`flow-${g.id}`}
        onKeyDown={(e) => {
          const d = e.key === 'ArrowRight' ? rtl : e.key === 'ArrowLeft' ? -rtl : 0
          if (d) { e.preventDefault(); move(d) } else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); w.go(placeOf(g)) } else if (e.key === 'Home' || e.key === 'End') { e.preventDefault(); setAt(e.key === 'Home' ? 0 : items.length - 1) }
        }}
        onClick={(e) => { const i = (e.target as Element).closest<HTMLElement>('[data-i]')?.dataset.i; if (i !== undefined && Number(i) !== n) setAt(Number(i)); else w.go(placeOf(g)) }}>
        {items.slice(Math.max(0, n - 7), n + 8).map((x) => <FlowCover key={keyOf(x)} g={x} i={items.indexOf(x)} off={(items.indexOf(x) - n) * rtl} />)}
      </div>
      <div className="w-flow-words" aria-live="polite"><Btn kind="quiet" icon="prev" label="The one before" disabled={n === 0} onClick={() => move(-1)} /><div><h2 dir="auto">{g.title}</h2><p>{g.pc ? onPc(g.pc) : [w.consoleOf(g.console)?.name, g.year, g.genres?.[0]].filter(Boolean).join(' · ')}</p></div><Btn kind="quiet" icon="next" label="The next one" disabled={n >= items.length - 1} onClick={() => move(1)} /></div>
      <div className="w-acts w-mid"><Btn kind="main" big icon="play" id="flow-play" onClick={() => playGame(w, g)}>Play</Btn><Btn big id="flow-more" onClick={() => w.go(placeOf(g))}>Details</Btn></div>
      <p className="w-flow-count">{(n + 1).toLocaleString()} of {total.toLocaleString()}</p>
    </div>
  )
}
function FlowCover({ g, i, off }: { g: Game; i: number; off: number }) {
  const w = useWorld()
  const [art] = usePicture(g.pc ? undefined : g.id, 'poster', 640)
  const pcArt = usePcCover(g.pc, 640)
  const src = g.pc ? pcArt : art
  const c = w.consoleOf(g.console)
  const a = Math.abs(off), s = Math.sign(off)
  return (
    <span className="w-flow-one" id={`flow-${g.id}`} role="option" aria-selected={off === 0} aria-label={g.title} data-i={i}
      style={{ transform: `translate(-50%, -50%) translateX(${off === 0 ? 0 : s * (62 + (a - 1) * 34)}%) translateZ(${off === 0 ? 0 : -140 - a * 26}px) rotateY(${off === 0 ? 0 : -s * 48}deg)`, zIndex: 20 - a, opacity: a > 6 ? 0 : 1 }}>
      <Shell console={g.console || ''} media={g.pc ? 'disc' : c?.media} style={w.look.pictures} mark={g.title} src={src} short={g.pc ? 'PC' : c?.short ?? ''} />
    </span>
  )
}

/** Side by side as on a shelf at home, spines out. In A to Z order a card stands before each new letter. */
function Spines({ items, first }: { items: Game[]; first?: boolean }) {
  const w = useWorld()
  const byName = items.every((g, i) => !i || items[i - 1].title.localeCompare(g.title) <= 0)
  const letter = (g: Game) => (/^\P{L}*\p{N}/u.test(g.title) ? '#' : g.title.match(/\p{L}/u)?.[0] ?? '#').toLocaleUpperCase()
  return (
    <div className="w-spines">{items.map((g, i) => {
      const c = w.consoleOf(g.console)
      const facts = [g.title, c?.name, g.favourite ? 'favorite' : '', g.plays ? 'in progress' : ''].filter(Boolean).join(', ')
      return (
        <span className="w-slot" key={keyOf(g)}>
          {byName && (!i || letter(items[i - 1]) !== letter(g)) && <span className="w-letter" aria-hidden="true">{letter(g)}</span>}
          <button type="button" className="w-book" style={colours(g.console || '')} aria-label={facts} data-first={(first && !i) || undefined} data-key={`g${keyOf(g)}`} onFocus={() => w.ambient(g.id, g.console)}
            onClick={() => w.go(placeOf(g))}>
            <i aria-hidden="true">{g.favourite ? '★' : g.plays ? '▶' : ''}</i><b dir="auto">{g.title}</b><small>{c?.short}</small>
          </button>
        </span>
      )
    })}</div>
  )
}

export function Covers({ items, total, next, first, layout, size }: { items: Game[]; total: number; next: () => void; first?: boolean; layout: Look['layout']; size: Look['size'] }) {
  if (layout === 'flow') return <Flow items={items} total={total} next={next} />
  if (layout === 'spines') return <><Spines items={items} first={first} /><Foot on={items.length < total} next={next} /></>
  return (
    <>
      <div className={layout === 'list' ? 'w-list' : `w-grid${layout === 'shelf' ? ' shelves' : ''}`} data-size={size}>{items.map((g, i) => <GameTile key={keyOf(g)} g={g} list={layout === 'list'} first={first && i === 0} />)}</div>
      <Foot on={items.length < total} next={next} />
    </>
  )
}

/** On a television: what the focused game is, without opening it. Its room is kept, so nothing jumps. */
function Preview({ items }: { items: Game[] }) {
  const w = useWorld()
  const g = items.find((x) => x.id === w.focused)
  const { data } = useAsk<{ overview?: string }>(g && !g.pc ? `/items/${g.id}` : null)
  return (
    <div className="w-preview-tv" aria-hidden="true">
      {g && <><b dir="auto">{g.title}</b><small>{[w.consoleOf(g.console)?.name, g.year, g.genres?.slice(0, 2).join(', ')].filter(Boolean).join(' · ')}</small>{data?.overview && <p dir="auto">{data.overview}</p>}</>}
    </div>
  )
}

/** The games of a console, or of a kind, or all of them, the way this person likes to see them. */
export function Shelves({ console: c, genre, first, pc = [], pcOnly, children }: { console?: string; genre?: string; first?: boolean; pc?: Game[]; pcOnly?: boolean; children?: ReactNode }) {
  const w = useWorld()
  const [look, setLook] = useLook()
  const [sort, setSort] = useUserPref('worldSort', 'title')
  const [fav, setFav] = useState(false)
  const [open, setOpen] = useState(false)
  const q = new URLSearchParams({ sort, ...(sort === 'title' ? {} : { desc: '1' }), ...(c && { console: c }), ...(genre && { genre }), ...(fav && { favourite: '1' }) }).toString()
  const library = useGames(q)
  const { next, waiting, error, retry } = library
  // The PCs' games stand among the others: by name or by when they were played, as far as the others have arrived;
  // for the orders that only a library knows, after them.
  const extra = useMemo(() => (fav ? pc.filter((g) => g.favourite) : pc), [fav, pc])
  const items = useMemo(() => {
    if (pcOnly) return [...extra].sort(sort === 'played' ? (a, b) => (b.lastPlayed ?? 0) - (a.lastPlayed ?? 0) : byTitle)
    if (!extra.length) return library.items
    const whole = library.items.length >= library.total
    if (sort === 'title') { const last = library.items[library.items.length - 1]; return [...library.items, ...extra.filter((g) => whole || (last && byTitle(g, last) <= 0))].sort(byTitle) }
    if (sort === 'played') return [...library.items, ...extra].sort((a, b) => (b.lastPlayed ?? 0) - (a.lastPlayed ?? 0))
    return whole ? [...library.items, ...extra] : library.items
  }, [library.items, library.total, extra, sort, pcOnly])
  const total = pcOnly ? items.length : library.total + extra.length
  return (
    <>
      <div className="w-tools one" data-block>
        <Btn kind="soft" icon={fav ? 'heart-on' : 'heart'} id="only-fav" pressed={fav} onClick={() => setFav(!fav)}>Favorites</Btn>
        <div className="w-tools-mid">{children}</div>
        <Btn kind="soft" icon="sort" id="sort" label={`Sort and view. Now ${SORTS.find((o) => o.value === sort)?.label}`} onClick={() => setOpen(true)}>{SORTS.find((o) => o.value === sort)?.label}</Btn>
      </div>
      {open && <Sheet title="Sort and view" onClose={() => setOpen(false)} className="w-sheet">
        <Pick label="Order" value={sort} options={SORTS} onChange={(v) => void setSort(v)} />
        <Pick label="Shown as" value={look.layout} options={[{ value: 'flow', label: 'Flow' }, { value: 'shelf', label: 'Shelf' }, { value: 'spines', label: 'Spines' }, { value: 'grid', label: 'Grid' }, { value: 'list', label: 'List' }]} onChange={(layout) => setLook({ layout })} />
        {(look.layout === 'grid' || look.layout === 'shelf') && <Pick label="Size of the covers" value={look.size} options={[{ value: 's', label: 'Small' }, { value: 'm', label: 'Medium' }, { value: 'l', label: 'Large' }]} onChange={(size) => setLook({ size })} />}
      </Sheet>}
      {error && !pcOnly ? <Failed what="These games" why={error} retry={retry} /> : waiting && !pcOnly ? <WaitRow /> : !items.length ? <Empty title={fav ? 'No favorites yet' : 'No games here'} text={fav ? 'Open a game and press the heart. It is then easy to find again.' : 'Nothing here fits what was asked for.'}>{fav && <Btn kind="main" onClick={() => setFav(false)}>Show all games</Btn>}</Empty>
        : <>{w.tv && look.layout !== 'flow' && <Preview items={items} />}<Covers items={items} total={total} next={next} first={first} layout={look.layout} size={look.size} /></>}
    </>
  )
}

export function Games() {
  const w = useWorld()
  const { data } = useAsk<HomeData>('/games/home')
  const total = w.consoles.reduce((n, c) => n + (c.totalGames ?? 0), 0)
  const kinds = (data?.shelves ?? []).filter((s) => s.kind === 'genre')
  const now = w.place.genre
  const pc = usePcGames().games
  const [pcOnly, setPcOnly] = useState(false)
  const all = total + (now ? 0 : pc.length)
  if (data && !data.recent.length && w.consoles.length && !all) return <><Head title="All games" /><NoGames /></>
  return (
    <>
      <Head title={now || 'All games'} sub={now ? 'One kind of game' : all ? count(all, 'game') : undefined} />
      {stuckIn(w.consoles) && <section className="w-fix"><Icon name="info" /><div><b>None of these can be played yet</b></div><Btn id="how-to-play" kind="soft" onClick={() => w.section({ at: 'home' })}>See what to do</Btn></section>}
      {!now && <div className="w-acts"><StarterGames added={false} quiet /></div>}
      <Waiting />
      <Shelves genre={now} first pc={now ? [] : pc} pcOnly={!now && pcOnly}>{(kinds.length > 1 || pc.length > 0) && !now && <div className="w-chips" role="group" aria-label="Kinds" data-scrolls>{pc.length > 0 && <button type="button" data-key="kpc" aria-pressed={pcOnly} onClick={() => setPcOnly(!pcOnly)}>PC games<small>{pc.length}</small></button>}{kinds.map((k) => <button key={k.name} type="button" data-key={'k' + k.name} onClick={() => w.go({ at: 'games', genre: k.name, title: k.name })}>{k.name}<small>{k.count}</small></button>)}</div>}</Shelves>
    </>
  )
}

export function Search() {
  const w = useWorld()
  const [q, setQ] = useState(w.place.q ?? '')
  const [asked, setAsked] = useState(q)
  useEffect(() => { const t = window.setTimeout(() => { setAsked(q.trim()); w.place.q = q }, 220); return () => window.clearTimeout(t) }, [q]) // eslint-disable-line react-hooks/exhaustive-deps
  const { data, error, retry } = useAsk<Page>(asked ? `/games?q=${encodeURIComponent(asked)}&limit=60` : null)
  const home = useAsk<HomeData>('/games/home')
  const pc = usePcGames().games
  const pcFound = asked ? pc.filter((g) => g.title.toLowerCase().includes(asked.toLowerCase())) : []
  const consoles = asked ? w.consoles.filter((c) => [c.name, c.short, ...(c.also ?? [])].some((n) => n.toLowerCase().includes(asked.toLowerCase()))).slice(0, 6) : []
  return (
    <>
      <div className="w-search" role="search"><Icon name="search" /><input data-first data-key="search" type="search" enterKeyHint="search" autoComplete="off" spellCheck={false} placeholder="A game or a console" aria-label="Search your games" value={q} onChange={(e) => setQ(e.target.value)}
        onKeyDown={(e) => { if (e.key === 'Escape' && q) { e.preventDefault(); e.stopPropagation(); setQ('') } }} />{q && <Btn kind="quiet" icon="close" label="Empty the search" onClick={() => setQ('')} />}</div>
      {!!consoles.length && <div className="w-chips" role="group" aria-label="Consoles">{consoles.map((c) => <button key={c.id} type="button" onClick={() => w.go({ at: 'console', console: c.id, title: c.name })}>{c.name}</button>)}</div>}
      {asked ? (error ? <Failed what="The search" why={error} retry={retry} /> : !data ? <Wait what="Looking" /> : !data.items.length && !pcFound.length ? (!consoles.length && <Empty title={`Nothing called “${asked}”`} text="Try fewer letters, or another word of its name." />)
        : <><h2 className="w-sub" role="status">{count(data.total + pcFound.length, 'game')}</h2><div className="w-grid">{[...data.items, ...pcFound].map((g) => <GameTile key={keyOf(g)} g={g} />)}</div></>)
        : <><h2 className="w-sub">Suggestions</h2><div className="w-grid">{[...pc.slice(0, 4), ...readyFirst(home.data?.recent ?? [], w.consoleOf)].slice(0, 12).map((g) => <GameTile key={keyOf(g)} g={g} />)}</div></>}
    </>
  )
}
