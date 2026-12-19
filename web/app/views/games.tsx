// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The games view: every page of WittyPlay's games. It is the routes the old app had, in a router that lives in memory:
//
//   /wittyplay/consoles            the consoles page            /wittyplay/library, /wittyplay/library/:id   a games library
//   /wittyplay/consoles/:id        one console's settings       /wittyplay/game/:id, /wittyplay/game/:id/file  a game's page, its .wittyplay file
//   /wittyplay/pictures            how games are pictured       /games, /games/library/:id, /games/game/:id   the TV pages
//
// all in WittyPlay's frame (status bar, tabs, dock, online invites), and two pages in the app's plain look, as the server's own
// library page and game page drew them: /library/:id (shelves, grid, list, sorts, letters) and /item/:id. The module's NativeView
// `wittyplay.games` opens those two (hello params `library`, `item`), with the view's height told to the page around it.
//
// What opened the view says where to start (hello params): `path` (a route above, with its query), else `item`, else `library`
// (with `console`), else `game` (WittyPlay's page of a game), else `console`, else the WittyPlay library. Everything the old app had
// outside these (the player, couch mode, Settings, the module's home page) is the host's: shell/Outside.tsx asks it.
import { lazy, Suspense, useEffect, useState, type ReactNode } from 'react'
import { Outlet, Route, useNavigate } from 'react-router-dom'
import { boot } from '../boot'
import PlayConsoles, { PlayConsoleSettings, PlayLibrary } from '../pages/PlayConsoles'
import PlayGame from '../pages/PlayGame'
import { PlayFrame } from '../shell/PlayChrome'
import { NotFound, Routed } from '../shell/Outside'
import { PLAY_CONSOLES, PLAY_LIBRARY, playGamePath } from '../shell/playPaths'
import Games, { GameScreen, GamesLibraryScreen } from '../tvmode/Games'
import { Spinner } from '../host/ui/Surface'
import { PlainGame, PlainLibrary, useEmbeddedHeight } from '../pages/games/Plain'

const PlayGameFile = lazy(() => import('../pages/PlayGameFile'))
const PlayPictures = lazy(() => import('../pages/PlayPictures'))

// The routes this view draws itself.
const INSIDE = /^\/(wittyplay\/(consoles|library|game|pictures)|games|library|item)(\/|$)/

type Params = { path?: unknown; library?: unknown; console?: unknown; game?: unknown; item?: unknown } | undefined
const id = (v: unknown) => (typeof v === 'string' || typeof v === 'number') && String(v) !== '' ? String(v) : ''

/** Where what opened the view asks to start, or null for the first page. */
export function startFor(p: Params): string | null {
  if (typeof p?.path === 'string' && p.path.startsWith('/')) return null
  const item = id(p?.item), game = id(p?.game), lib = id(p?.library), con = id(p?.console)
  if (item) return `/item/${encodeURIComponent(item)}`
  if (lib) return `/library/${encodeURIComponent(lib)}${con ? `?console=${encodeURIComponent(con)}` : ''}`
  if (game) return playGamePath(game)
  if (con) return `${PLAY_CONSOLES}/${encodeURIComponent(con)}?console=${encodeURIComponent(con)}`
  return null
}

// The first page is where what opened the view says; nothing is drawn (and nothing asked for) until it has been moved to.
function Start({ to, children }: { to: string | null; children: ReactNode }) {
  const go = useNavigate()
  const [ready, setReady] = useState(!to)
  useEffect(() => { if (to) { go(to, { replace: true }); setReady(true) } }, []) // eslint-disable-line react-hooks/exhaustive-deps
  return ready ? <>{children}</> : null
}

const Framed = () => <PlayFrame><Outlet /></PlayFrame>

// Drawn inside another page (the NativeView): its height is told to it.
function Embedded({ on }: { on: boolean }) {
  useEmbeddedHeight(on)
  return null
}

void boot(PLAY_LIBRARY, (hello) => {
  const params = hello.params as Params
  return (
    <Start to={startFor(params)}>
      <Embedded on={!!(id(params?.item) || (id(params?.library) && !id(params?.game)))} />
      <Suspense fallback={<Spinner />}>
        <Routed inside={INSIDE}>
          <Route element={<Framed />}>
            <Route path="/wittyplay/consoles" element={<PlayConsoles />} />
            <Route path="/wittyplay/consoles/:id" element={<PlayConsoleSettings />} />
            <Route path="/wittyplay/library" element={<PlayLibrary />} />
            <Route path="/wittyplay/library/:id" element={<PlayLibrary />} />
            <Route path="/wittyplay/game/:id" element={<PlayGame />} />
            <Route path="/wittyplay/game/:id/file" element={<PlayGameFile />} />
            <Route path="/wittyplay/pictures" element={<PlayPictures />} />
            <Route path="/games" element={<Games />} />
            <Route path="/games/library/:id" element={<GamesLibraryScreen />} />
            <Route path="/games/game/:id" element={<GameScreen />} />
          </Route>
          <Route path="/library/:id" element={<PlainLibrary />} />
          <Route path="/item/:id" element={<PlainGame />} />
          <Route path="*" element={<NotFound />} />
        </Routed>
      </Suspense>
    </Start>
  )
})
