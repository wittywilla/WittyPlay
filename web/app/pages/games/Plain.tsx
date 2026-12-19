// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A games library's own page and a game's own page in the app's plain look (no WittyPlay frame): what the module's NativeView
// `wittyplay.games` draws inside the server's library page (params.library) and game page (params.item), with its own heading.
// Links stay in the view (/item/:id, /library/:id); Play is the host's player.
import { useCallback, useEffect, useRef, useState } from 'react'
import { useParams } from 'react-router-dom'
import { api, type Item } from '../../host/api'
import { host } from '../../bridge'
import { EmptyState, LoadError, Spinner } from '../../host/components/common'
import { IconGamepad } from '../../host/icons'
import { useApp } from '../../host/state'
import GameDetails from './Details'
import GamesLibrary from './Library'

/** The height of the page, told to the page around it when this view is drawn inside one (witty.resize), as it grows and shrinks. */
export function useEmbeddedHeight(on: boolean) {
  const last = useRef(-1)
  useEffect(() => {
    if (!on) return
    const send = () => {
      const h = Math.ceil(document.documentElement.scrollHeight)
      if (h === last.current) return
      last.current = h
      void host().resize(h).catch(() => {})
    }
    const ro = new ResizeObserver(send)
    ro.observe(document.documentElement)
    ro.observe(document.body)
    send()
    return () => ro.disconnect()
  }, [on])
}

export function PlainLibrary() {
  const { id } = useParams()
  const { libraries, loading } = useApp()
  const lib = libraries.find((l) => String(l.id) === id && l.type === 'games')
  if (loading && !lib) return <Spinner />
  if (!lib) return <EmptyState icon={<IconGamepad />} title="No games library here" text="This library isn’t a games library, or you can’t see it." />
  return <GamesLibrary key={lib.id} lib={lib} />
}

export function PlainGame() {
  const { id } = useParams()
  const [it, setIt] = useState<Item | null>(null)
  const [failed, setFailed] = useState(false)
  const load = useCallback(() => api.get<Item>(`/games/${id}`).then((i) => { setIt(i); setFailed(false) }).catch(() => setFailed(true)), [id])
  useEffect(() => { void load() }, [load])
  if (failed) return <LoadError what="This game" onRetry={() => { void load() }} />
  if (!it || String(it.id) !== id) return <Spinner />
  return <GameDetails it={it} reload={() => { void load() }} />
}
