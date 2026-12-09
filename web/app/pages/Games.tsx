// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { lazy, Suspense, useEffect, useMemo, useState } from 'react'
import { useNavigate, useParams, useSearchParams } from 'react-router-dom'
import { api, getToken, mediaUrl, posterUrl, serverBase, type Item } from '@wms/app/api'
import { LoadError, Spinner } from '@wms/app/components/common'
import { reportClient, setLogSession } from '@wms/app/errorReport'
import { useApp } from '@wms/app/state'
import { getConsoles, knownConsoles, useConsoles, useSettingsHost } from './games/consoles'
import type { Background, ControllerData, ControlsData, PlayHost, PrepareStatus, Profile, ProfileHost, SessionInfo } from '../../index'
import { useGameRemote } from '@wms/app/remote/pageTargets'
import { playGamePath } from '../shell/playPaths'
import { joinedGame } from '../shell/invites'
import { stopPath } from '../../saves'
import './games.css'

// Games: what the game pages share, and the page that holds the player. The library and a
// game's own page are in games/.
// The player itself is WittyPlay (the web folder of WittyPlay's repository), loaded only when a game
// is opened.

// In WittyPlay itself, its own player (module API 5).
const GamePlayer = lazy(() => import('../../Player')) as any // eslint-disable-line @typescript-eslint/no-explicit-any
const CorePicker = lazy(() => import('./games/CorePicker'))
// A game played with a standalone emulator has a player of its own: /game/{id}?emulator=.
const EmulatorPlay = lazy(() => import('./games/EmulatorPlay'))

// chooseCore, for an administrator: the game menu's way to the core picker, drawn by this page over
// the player. It answers restart (start the game again on the new core, without resuming: a state
// from the old core won't load in it), later (the next start uses it) or none (nothing changed). A
// player from before it doesn't ask, and keeps its own way to Settings.
export type CoreChoiceAnswer = 'restart' | 'later' | 'none'
type HostWithCores = PlayHost & { chooseCore?: () => Promise<CoreChoiceAnswer> }
const Controllers = lazy(() => import('../../Player').then((m) => ({ default: m.ControllersPage }))) as any // eslint-disable-line @typescript-eslint/no-explicit-any

// Controller profiles and the background, through the same routes a TV app uses.
const profileHost: ProfileHost = {
  list: () => api.get<Profile[]>('/modules/wittyplay/game-profiles'),
  create: (p) => api.post<Profile>('/modules/wittyplay/game-profiles', p),
  update: (id, p) => api.put<Profile>(`/modules/wittyplay/game-profiles/${id}`, p),
  remove: async (id) => { await api.del(`/modules/wittyplay/game-profiles/${id}`) },
  copy: (id) => api.post<Profile>(`/modules/wittyplay/game-profiles/${id}/copy`),
  setActive: (id, active) => api.post<Profile>(`/modules/wittyplay/game-profiles/${id}/active`, { active }),
  exportFile: async (ids) => JSON.stringify(await api.get(`/modules/wittyplay/game-profiles/export?${(ids || []).map((i) => `id=${i}`).join('&')}`), null, 2),
  importFile: (text) => sendBytes('POST', '/modules/wittyplay/game-profiles/import', text),
  setBackground: (b) => api.put<Background>('/modules/wittyplay/game-background', b),
  uploadBackground: (f) => sendBytes('PUT', '/modules/wittyplay/game-background/image', f),
  removeBackground: () => api.del<Background>('/modules/wittyplay/game-background'),
  backgroundUrl: (v) => mediaUrl('/api/modules/wittyplay/game-background/image') + (mediaUrl('/api/modules/wittyplay/game-background/image').includes('?') ? '&' : '?') + `v=${v}`,
}

// The body as it is, for a picture or a file. The server looks inside to see what it is.
async function sendBytes<T>(method: string, path: string, body: BodyInit): Promise<T> {
  const headers: Record<string, string> = {}
  const tok = getToken()
  if (tok) headers.Authorization = 'Bearer ' + tok
  const res = await fetch(`${serverBase()}/api${path}`, { method, headers, body, credentials: 'same-origin' })
  const data = await res.json().catch(() => null)
  if (!res.ok) throw new Error(data?.error || 'That didn’t work')
  return data as T
}

let knownControllers: Promise<ControllerData> | null = null
const getControllers = () => {
  if (!knownControllers) knownControllers = api.get<ControllerData>('/modules/wittyplay/game-controllers')
  knownControllers.catch(() => { knownControllers = null })
  return knownControllers
}

// The full-window page around the player, and the player's way to the API.
export function GamePage() {
  const { id } = useParams()
  const nav = useNavigate()
  const [params] = useSearchParams()
  const [it, setIt] = useState<Item | null>(null)
  const [err, setErr] = useState('')
  const [choosing, setChoosing] = useState<{ answer: (a: CoreChoiceAnswer) => void } | null>(null)
  const { user } = useApp()
  const settingsHost = useSettingsHost(!!user?.isAdmin)
  useEffect(() => { Promise.all([api.get<Item>(`/items/${id}`), getConsoles().then((l) => { for (const c of l) knownConsoles.set(c.id, c.short) }).catch(() => {})]).then(([i]) => setIt(i)).catch((e) => setErr(e.message)) }, [id])
  // A seat in someone else's game (?join=, or ?invite= accepted first: shell/invites.ts): the player streams
  // their session, and leaving gives up the seat rather than stopping their game.
  const joined = useMemo(() => joinedGame(params), [params])
  const host = useMemo<HostWithCores | null>(() => {
    if (!it) return null
    const seat = joined.join || joined.invite
    let seatSid = joined.join // an invite, once accepted, is this seat: starting again doesn't accept it twice
    return {
      ...settingsHost,
      itemId: it.id, title: it.title, consoleId: it.console || '', consoleName: consoleName(it.console || ''), resume: params.get('resume') === '1', safeMode: params.get('safe') === '1',
      startSlot: Number(params.get('slot') || 0) || undefined, cover: it.poster ? `${posterUrl(it)}&w=480` : undefined,
      openSettings: () => nav('/settings/gaming'),
      chooseCore: user?.isAdmin ? () => new Promise<CoreChoiceAnswer>((answer) => setChoosing({ answer })) : undefined,
      joined: !!seat,
      prepare: seat ? undefined : () => api.post<PrepareStatus>(`/modules/wittyplay/games/${it.id}/prepare`),
      start: seat
        ? async () => {
          const sid = seatSid || (seatSid = (await api.post<{ sid: string }>(`/modules/wittyplay/games/online/invites/${encodeURIComponent(joined.invite!)}/accept`)).sid)
          const s = await api.get<SessionInfo>(`/modules/wittyplay/play/${encodeURIComponent(sid)}?client=browser`)
          // Accepted: the address becomes the seat's, so reloading plays it again rather than asking for a used invite.
          if (joined.invite) window.history.replaceState(window.history.state, '', `${window.location.pathname}?join=${encodeURIComponent(sid)}`)
          setLogSession(s.id)
          return s
        }
        : (resume, safeMode) => api.post<SessionInfo>(`/modules/wittyplay/games/${it.id}/play`, { resume, safeMode, client: 'browser' }).then((s) => { setLogSession(s.id); return s }),
      report: (level, message) => reportClient({ level, kind: 'game', message, module: 'wittyplay' }),
      relaunch: ({ resume, safeMode }) => {
        if (seat) { window.location.reload(); return }
        const q = [resume ? 'resume=1' : '', safeMode ? 'safe=1' : ''].filter(Boolean).join('&')
        window.location.assign(window.location.pathname + (q ? '?' + q : ''))
      },
      controls: (device) => api.get<any>(`/modules/wittyplay/consoles/${it.console}/controls?device=${encodeURIComponent(device)}&game=${it.id}`),
      controllers: getControllers, profiles: profileHost,
      saveControl: async (s) => { await api.put(`/modules/wittyplay/consoles/${it.console}/controls`, s) },
      stop: async (sid, save) => {
        setLogSession(null)
        if (seat) await api.del(`/modules/wittyplay/play/${sid}/seats/${user?.id ?? 0}`).catch(() => {})
        else await api.del(stopPath(sid, save))
      },
      // The stream, the same for every device: docs/GAMING-STREAM.md.
      stream: (sid, hello, sdp) => api.post(`/modules/wittyplay/play/${sid}/stream`, { hello, sdp }),
      // As for pictures and sound: over HTTPS in a browser the sign-in cookie comes along.
      streamUrl: (sid) => {
        const url = mediaUrl(`/api/modules/wittyplay/play/${sid}/stream`)
        return (url.startsWith('http') ? url : window.location.origin + url).replace(/^http/, 'ws')
      },
      action: (sid, type, slot, on, extra) => api.post(`/modules/wittyplay/play/${sid}/action`, { type, slot: slot ?? 0, on: !!on, ...extra }),
      // A game always closes to its own page in WittyPlay (pages/PlayGame.tsx), wherever it was started.
      close: () => nav(playGamePath(it.id), { replace: true }),
    }
  }, [it, settingsHost, user?.isAdmin, user?.id, joined])
  // Another device can see that a game is on here, and stop it (docs/REMOTE-PROTOCOL.md).
  useGameRemote(it?.id || 0, () => host?.close())
  if (err) return <div className="wp-page-error" role="alert"><LoadError what="This game" onRetry={() => window.location.reload()} /><p className="muted">{err}</p></div>
  if (!host) return <Spinner />
  const emulator = params.get('emulator')
  if (emulator && it) return <Suspense fallback={<Spinner />}><EmulatorPlay it={it} emulator={emulator} onClose={host.close} /></Suspense>
  return (
    <>
      <Suspense fallback={<Spinner />}><GamePlayer host={host} /></Suspense>
      {choosing && it && (
        <Suspense fallback={null}>
          <CorePicker scope={{ kind: 'game', itemId: it.id, title: it.title, consoleShort: consoleName(it.console || '') }} playing
            onClose={(picked) => { choosing.answer(!picked ? 'none' : picked.restart ? 'restart' : 'later'); setChoosing(null) }} />
        </Suspense>
      )}
    </>
  )
}

const consoleName = (id: string) => knownConsoles.get(id) || id.toUpperCase()

// The controller screen on a page of its own: the game menu has the same one.
export function ControllersScreen() {
  const nav = useNavigate()
  const [params, setParams] = useSearchParams()
  const consoles = useConsoles()
  const consoleId = params.get('console') || consoles.find((c) => c.ready)?.id || consoles[0]?.id || ''
  const controls = useMemo(() => (id: string, device: string) => api.get<ControlsData>(`/modules/wittyplay/consoles/${encodeURIComponent(id)}/controls?device=${encodeURIComponent(device)}`), [])
  if (!consoleId) return <><h1 className="sr-only">Controllers</h1><Spinner /></>
  return (
    <Suspense fallback={<Spinner />}>
      <h1 className="sr-only">Controllers</h1>
      <Controllers profiles={profileHost} controls={controls} controllers={getControllers} consoles={consoles} consoleId={consoleId}
        onConsole={(id: string) => setParams({ console: id }, { replace: true })} saveControl={async (id: string, s: unknown) => { await api.put(`/modules/wittyplay/consoles/${id}/controls`, s) }} onClose={() => nav(-1)} />
    </Suspense>
  )
}
