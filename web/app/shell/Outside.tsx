// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Where a page of the old app sat outside WittyPlay's own pages (an item's page, a library of the server, Settings, the player,
// couch mode, the module's home page), a view has no address to go to: it asks the host (witty.navigate, witty.play). Pages still
// link to those addresses; a link or a navigation to one is caught by <Routed>, which makes the host's call and puts the view back where
// it was. What a host call can't carry (a query: which save, which console) is lost.
import { useEffect, useRef, type ReactNode } from 'react'
import { Routes, useLocation, useNavigate, useNavigationType } from 'react-router-dom'
import { host, why } from '../bridge'
import { toast } from '../host/state'
import { openPlayer } from './openPlayer'
import { startOf, type PlayStart } from './playPaths'

/** What the host is asked to do for an address outside the view. */
type Params = Record<string, string>
export type Away = { to: { page: string; params?: Params } | { view: string; params?: Params } } | { play: PlayStart }

// What the address asked (its query) goes as params: the view or page has them in its hello.
const asked = (search: string) => {
  const p: Params = Object.fromEntries(new URLSearchParams(search))
  return Object.keys(p).length ? { params: p } : {}
}
const pageOf = (id: string, search: string): Away => ({ to: { page: id, ...asked(search) } })
const viewOf = (id: string, search: string): Away => ({ to: { view: id, ...asked(search) } })

/** The host's call for an address of the old app that this view does not draw, or null when it is not one of those. */
export function outside(pathname: string, search = ''): Away | null {
  let m: RegExpExecArray | null
  if (pathname === '/' || pathname === '') return pageOf('home', '')
  if ((m = /^\/game\/(\d+)\/?$/.exec(pathname))) {
    const start = startOf({ item: m[1], ...Object.fromEntries(new URLSearchParams(search)) })
    return start ? { play: start } : null
  }
  if ((m = /^\/item\/(\d+)\/?$/.exec(pathname))) return { to: { page: 'detail', params: { item: m[1] } } }
  if ((m = /^\/library\/(\d+)\/?$/.exec(pathname))) return { to: { page: 'library', params: { library: m[1] } } }
  if (pathname === '/big' || pathname.startsWith('/big/')) return viewOf('couch', '')
  if (pathname === '/controllers') return viewOf('controllers', search)
  if ((m = /^\/page\/([\w-]+)\/?$/.exec(pathname))) return pageOf(m[1], search)
  if (pathname === '/search') return pageOf('search', search)
  // Settings: the module's own parts are its views; the rest is the server's.
  if (pathname === '/settings/games' || pathname === '/wittyplay/settings') return viewOf('preferences', search)
  if (pathname === '/settings/gaming' || pathname === '/settings/emulators') return viewOf('store', '')
  if (pathname === '/settings/metadata' || pathname === '/settings/game-metadata') return viewOf('metadata', '')
  if (pathname.startsWith('/settings') || pathname.startsWith('/wittyplay/settings')) return pageOf('settings', '')
  return null
}

/** Does what the host is asked for. */
export async function goAway(a: Away): Promise<void> {
  try {
    if ('play' in a) await openPlayer(a.play)
    else await host().navigate(a.to)
  } catch (e) {
    toast(why(e))
  }
}

/**
 * The routes of a view, with the addresses that leave it handled: asking the host for one, then keeping the page the person was on
 * (it is never unmounted, so its place and what was typed stay). `inside` says which addresses the view draws itself; any other
 * address of the old app (outside()) is the host's. Opened at such an address, there is no page to keep: a notice with a button.
 */
export function Routed({ inside, children }: { inside: RegExp; children: ReactNode }) {
  const loc = useLocation()
  const nav = useNavigate()
  const type = useNavigationType()
  const kept = useRef(loc)
  const away = !inside.test(loc.pathname) ? outside(loc.pathname, loc.search) : null
  if (!away) kept.current = loc
  useEffect(() => {
    if (!away) return
    void goAway(away)
    if (type === 'PUSH') nav(-1)
  }, [loc.key]) // eslint-disable-line react-hooks/exhaustive-deps
  if (away && type !== 'PUSH') {
    return (
      <div className="wp-empty" role="status">
        <h2>This opens in the app</h2>
        <p className="muted">It was asked for. If nothing opened, the app around this page can’t open it yet.</p>
        <button type="button" className="btn" onClick={() => { void goAway(away) }}>Try again</button>
      </div>
    )
  }
  return <Routes location={away ? kept.current : loc}>{children}</Routes>
}

/** A page this view does not have. */
export function NotFound() {
  return (
    <div className="wp-empty" role="status">
      <h2>That page isn’t here</h2>
      <p className="muted">This page of WittyPlay isn’t one this view shows.</p>
    </div>
  )
}
