// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A games library in WittyPlay (/wittyplay/library/:id): every game it holds, a row for each console, the way WittyPlay draws games (in
// their case or cartridge, or their box art, as chosen in Game pictures). Search finds any of them; a console's All shows every one of its
// games as a grid; each game opens its own page. What a scan wasn't sure about ("files need a look") is offered at the top, to an admin.
// Built for a controller first: every row is a line a d-pad walks, entered at its first game.
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import { api, type Item, type Library } from '../host/api'
import type { GameConsole } from '../gameTypes'
import { IconLeft, IconRefresh, IconSearch } from '../host/icons'
import { useApp } from '../host/state'
import { Spinner } from '../host/ui/Surface'
import { GameArtContext, GlyphContext, RowLayoutContext } from '../host/sdui/render/glyphs'
import { useUserPref } from '../host/ui/userPrefs'
import { useChooseThenOpen } from '../useChooseThenOpen'
import { playGamePath } from '../shell/playPaths'
import { GameReviewBanner } from './GameReview'
import { PlayTabsRow } from './PlayConsoles'
import { RefreshLibraryDetails } from './games/RefreshDetails'
import { TileSizeSwitch } from '../shell/GamePictureArt'
import { LayoutSwitch } from '../shell/playPads'
import { useMedia } from '../host/shell/useNav'
import { useCover } from '../shell/ItemPicture'
import { GameName, useGameName } from './games/GameName'

const ROW = 24
const PAGE = 60

// The details panel beside the games (a switch, per profile; on to begin with): the game moved to or clicked, the way Recent's
// grid and list show it. Under 760 pixels wide there's no room beside the games, so it's not drawn there.
const PANEL_KEY = 'wittyplayLibraryPanel'
type Shown = { it: Item; short: string }
// pick shows a game in the panel; chosen is the one shown there.
const PickContext = createContext<{ pick: (s: Shown) => void; chosen: Item['id'] | null } | null>(null)

function usePanel(): [boolean, (on: boolean) => void] {
  const [saved, save] = useUserPref<boolean | null>(PANEL_KEY, null)
  return [saved !== false, (on) => { void save(on).catch(() => {}) }]
}

export function PanelSwitch() {
  const [on, setOn] = usePanel()
  return (
    <div className="wplay-layout-switch wpl-panel-switch" role="group" aria-label="Details panel">
      <button type="button" aria-pressed={on} aria-label="Details panel" title={on ? 'Hide the details panel' : 'Show the details panel'} onClick={() => setOn(!on)}>
        <svg viewBox="0 0 24 24" width="22" height="22" fill="currentColor" aria-hidden="true"><rect x="2" y="4" width="11" height="16" rx="1.5" opacity=".45" /><rect x="15" y="4" width="7" height="16" rx="1.5" /></svg>
      </button>
    </div>
  )
}

// The panel: the game's cover, logo, title, Play and its page, then what's known of it (WittyPlay's bio, as on Recent).
function GamePanel({ shown }: { shown: Shown | null }) {
  const art = useContext(GameArtContext)
  const glyph = useContext(GlyphContext)
  const image = useCover(shown?.it, 'hero')
  const { name, label } = useGameName(shown?.it)
  if (!shown) return <aside className="sdui-detail wpl-panel" aria-live="polite"><p className="wpl-panel-empty">Click a game, or move to one, to see it here.</p></aside>
  const { it, short } = shown
  const args = { itemId: String(it.id), console: short || it.console || '', image, title: name }
  const title = (
    <>
      <b className="sdui-detail-title"><GameName item={it} /></b>
    </>
  )
  const actions = (
    <div className="sdui-detail-actrow" data-nav-group>
      <div className="sdui-detail-actions">
        <Link className="btn primary" to={`/game/${it.id}`}>{glyph?.('a')} Play</Link>
        <Link className="btn" to={playGamePath(it.id)}>{glyph?.('y')} Details</Link>
      </div>
      {art?.detail?.(args)}
    </div>
  )
  return (
    <aside className={'sdui-detail wpl-panel' + (art?.bio ? ' has-bio' : '')} aria-live="polite" aria-label={`${label}: details`}>
      {art?.bio ? art.bio({ ...args, top: art.cover?.(args), actions, children: title }) : <>{art?.cover?.(args)}{title}{actions}</>}
    </aside>
  )
}

// One game: drawn as WittyPlay draws it, its name under it, opening its page. Moving to it (arrows, a remote, a pad) shows it in the
// panel; with a pointer a click shows it and the panel stays on it, and a second click, a double-click or Enter opens its page.
function GameTile({ it, short }: { it: Item; short: string }) {
  const art = useContext(GameArtContext)
  const panel = useContext(PickContext)
  const press = useChooseThenOpen()
  const image = useCover(it, 'card')
  const { name, label } = useGameName(it)
  const drawn = art?.art({ itemId: String(it.id), console: short || it.console || '', image, title: name })
  const show = panel ? () => panel.pick({ it, short }) : undefined
  return (
    <Link className="wpl-game" to={playGamePath(it.id)} aria-label={label + (it.year ? `, ${it.year}` : '')} onFocus={show}
      aria-current={panel?.chosen === it.id ? 'true' : undefined}
      onPointerDown={panel ? () => press.press(panel.chosen === it.id) : undefined}
      onClick={panel ? (e) => { if (!press.opens(e.detail)) { e.preventDefault(); show?.() } } : undefined}>
      <span className="wpl-game-art">{drawn ?? (image ? <img src={image} alt="" loading="lazy" /> : <span className="wpl-game-blank">{name}</span>)}</span>
      <span className="wpl-game-name"><GameName item={it} /></span>
    </Link>
  )
}

// A console's row: its games sideways (or as a grid or a list, as the layout switch says), and All for the rest.
function ConsoleRow({ lib, c }: { lib: Library; c: GameConsole }) {
  const layout = useContext(RowLayoutContext)
  const [items, setItems] = useState<Item[] | null>(null)
  const [, setParams] = useSearchParams()
  useEffect(() => {
    let on = true
    api.get<{ items: Item[] }>(`/games?library=${lib.id}&console=${encodeURIComponent(c.id)}&sort=rating&limit=${ROW}`)
      .then((r) => { if (on) setItems(r.items || []) }).catch(() => { if (on) setItems([]) })
    return () => { on = false }
  }, [lib.id, c.id])
  if (items && items.length === 0) return null
  return (
    <section className="wpl-row" aria-labelledby={`wpl-${c.id}`}>
      <div className="wpl-row-head">
        <h2 id={`wpl-${c.id}`}>{c.short || c.name}{c.count ? <span className="wpl-count">{c.count.toLocaleString()}</span> : null}</h2>
        <button type="button" className="wpl-all" onClick={() => setParams({ console: c.id })}>All</button>
      </div>
      {items === null ? <div className="wpl-wait"><Spinner /></div> : (
        <div className={'wpl-line layout-' + layout} data-nav-group data-nav-entry=":scope > :first-child">
          {items.map((it) => <GameTile key={it.id} it={it} short={c.short} />)}
        </div>
      )}
    </section>
  )
}

// Every game of a console, or every game a search finds: a grid (a list with the List layout), more as it scrolls.
function GameGrid({ lib, consoleId, query, short }: { lib: Library; consoleId: string; query: string; short: string }) {
  const layout = useContext(RowLayoutContext)
  const [items, setItems] = useState<Item[]>([])
  const [total, setTotal] = useState<number | null>(null)
  const [busy, setBusy] = useState(false)
  const end = useRef<HTMLDivElement>(null)
  const base = `/games?library=${lib.id}&sort=title${consoleId ? `&console=${encodeURIComponent(consoleId)}` : ''}${query ? `&q=${encodeURIComponent(query)}` : ''}`
  const more = useCallback((from: number) => {
    setBusy(true)
    api.get<{ items: Item[]; total: number }>(`${base}&limit=${PAGE}&offset=${from}`)
      .then((r) => { setItems((x) => (from === 0 ? r.items || [] : [...x, ...(r.items || [])])); setTotal(r.total ?? null) })
      .catch(() => setTotal(0)).finally(() => setBusy(false))
  }, [base])
  useEffect(() => { setItems([]); setTotal(null); more(0) }, [more])
  useEffect(() => {
    const el = end.current
    if (!el) return
    // The last word counts: a busy device gives several changes at once, the first of them out of date.
    const io = new IntersectionObserver((e) => { if (e[e.length - 1].isIntersecting && !busy && total !== null && items.length < total) more(items.length) }, { rootMargin: '600px' })
    io.observe(el)
    return () => io.disconnect()
  }, [busy, total, items.length, more])
  if (total === 0) return <p className="wpl-empty">{query ? `Nothing here matches “${query}”.` : 'No games for this console yet.'}</p>
  return (
    <>
      {total !== null && <p className="wpl-found" role="status">{total.toLocaleString()} {total === 1 ? 'game' : 'games'}</p>}
      <div className={'wpl-grid layout-' + layout} data-nav-group data-nav-entry=":scope > :first-child">
        {items.map((it) => <GameTile key={it.id} it={it} short={short} />)}
      </div>
      <div ref={end} aria-hidden="true" />
      {busy && <div className="wpl-wait"><Spinner /></div>}
    </>
  )
}

// What the server says of the library's scan: waiting for its turn behind another library's,
// going on, or not (GET /api/libraries/{id}/scan). Asked once, and every few seconds while a scan
// waits or runs; when it ends, onDone asks for the games again.
type ScanState = 'waiting' | 'scanning' | 'idle' | null
function useLibraryScan(id: number, onDone: () => void): ScanState {
  const [state, setState] = useState<ScanState>(null)
  const done = useRef(onDone)
  done.current = onDone
  useEffect(() => {
    let live = true, timer = 0, was = false
    const poll = async () => {
      try {
        const r = await api.get<{ scanning: boolean; progress?: { phase?: string } | null }>(`/libraries/${id}/scan`)
        if (!live) return
        setState(r.scanning ? (r.progress?.phase === 'waiting' ? 'waiting' : 'scanning') : 'idle')
        if (was && !r.scanning) done.current()
        was = r.scanning
        if (r.scanning) timer = window.setTimeout(poll, 3000)
      } catch { if (live) setState('idle') }
    }
    void poll()
    return () => { live = false; window.clearTimeout(timer) }
  }, [id])
  return state
}

// A library with no games yet: waiting to be scanned behind another library, being scanned, or
// scanned and empty. Before, a library queued behind a big scan said "No games found" (#553).
function emptyWords(state: ScanState, admin: boolean): string {
  if (state === 'waiting') return 'Waiting to be scanned. Another library is being scanned first, and the games appear as soon as this one’s turn comes.'
  if (state === 'scanning') return 'Scanning… Games appear as they are found.'
  return 'No games found in this library yet.' + (admin ? ' Scan to look through its folders.' : '')
}

export default function PlayLibraryView({ lib }: { lib: Library }) {
  const { user } = useApp()
  const [params, setParams] = useSearchParams()
  const consoleId = params.get('console') || ''
  const q = params.get('q') || ''
  const [draft, setDraft] = useState(q)
  const [consoles, setConsoles] = useState<GameConsole[] | null>(null)
  const [version, setVersion] = useState(0)
  const [scanning, setScanning] = useState(false)
  useEffect(() => { setDraft(q) }, [q])
  useEffect(() => {
    api.get<GameConsole[]>(`/modules/wittyplay/games/consoles?library=${lib.id}`).then((cs) => setConsoles(cs.filter((c) => (c.count || 0) > 0).sort((a, b) => (b.count || 0) - (a.count || 0)))).catch(() => setConsoles([]))
  }, [lib.id, version])
  // Searching as someone types, a moment after they stop.
  useEffect(() => {
    if (draft === q) return
    const t = window.setTimeout(() => setParams((p) => { const n = new URLSearchParams(p); if (draft) n.set('q', draft); else n.delete('q'); return n }, { replace: true }), 300)
    return () => window.clearTimeout(t)
  }, [draft]) // eslint-disable-line react-hooks/exhaustive-deps
  const scan = async () => {
    setScanning(true)
    try { await api.post(`/libraries/${lib.id}/scan`) } catch { /* the library's own page says why */ }
    window.setTimeout(() => { setScanning(false); setVersion((v) => v + 1) }, 4000)
  }
  const total = useMemo(() => (consoles || []).reduce((n, c) => n + (c.count || 0), 0), [consoles])
  const queue = useLibraryScan(lib.id, () => setVersion((v) => v + 1))
  const [panelOn] = usePanel()
  // A phone has no room beside the games: no panel, so a tap opens the game's page at once. A panel drawn under the games
  // put its Play behind the dock, where a tap went to the dock instead.
  const phone = useMedia('(max-width: 759px)')
  const panel = panelOn && !phone
  const [shown, setShown] = useState<Shown | null>(null)
  const picker = useMemo(() => (panel ? { pick: setShown, chosen: shown?.it.id ?? null } : null), [panel, shown?.it.id])
  useEffect(() => { setShown(null) }, [consoleId, q])
  const chosen = consoles?.find((c) => c.id === consoleId)
  return (
    <div className="wpl">
      {!consoleId && !q && <PlayTabsRow current="all" />}
      <header className="wpl-head">
        {consoleId && <button type="button" className="wpl-back" onClick={() => setParams({})} aria-label="Back to every console"><IconLeft /></button>}
        <h1>{chosen ? chosen.name : lib.name}</h1>
        {!consoleId && total > 0 && <span className="wpl-count" aria-label={`${total.toLocaleString()} games`}>{total.toLocaleString()}</span>}
        <label className="wpl-search">
          <IconSearch />
          <input type="search" value={draft} onChange={(e) => setDraft(e.target.value)} placeholder={chosen ? `Search ${chosen.short || chosen.name} games` : 'Search these games'} aria-label="Search these games" />
        </label>
        {user?.isAdmin && <button type="button" className="wpl-btn" onClick={() => void scan()} disabled={scanning}><IconRefresh /> {scanning ? 'Looking…' : 'Scan'}</button>}
        {user?.isAdmin && !consoleId && <RefreshLibraryDetails libraryId={lib.id} className="wpl-btn" />}
        {/* The tab row, with the size and layout switches at its end, is only on the top page: a console's games and a search
            have the switches here instead. */}
        <div className="wplay-switches wpl-switches">{(consoleId || q) && <><TileSizeSwitch /><LayoutSwitch only={['grid', 'list']} /></>}<PanelSwitch /></div>
      </header>
      {user?.isAdmin && <div className="wpl-review"><GameReviewBanner libraryId={lib.id} consoles={consoles || []} version={version} onChanged={() => setVersion((v) => v + 1)} /></div>}
      <PickContext.Provider value={picker}>
        <div className={'wpl-body' + (panel ? ' with-panel' : '')}>
          <div className="wpl-games">
            {q || consoleId
              ? <GameGrid key={`${consoleId}|${q}`} lib={lib} consoleId={consoleId} query={q} short={chosen?.short || ''} />
              : consoles === null ? <div className="wpl-wait"><Spinner /></div>
                : consoles.length === 0 ? <p className="wpl-empty" role="status">{emptyWords(queue, !!user?.isAdmin)}</p>
                  : consoles.map((c) => <ConsoleRow key={c.id} lib={lib} c={c} />)}
          </div>
          {panel && <GamePanel shown={shown} />}
        </div>
      </PickContext.Provider>
    </div>
  )
}
