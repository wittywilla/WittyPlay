// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { lazy, Suspense, useEffect, useMemo, useState } from 'react'
import { useSearchParams } from 'react-router-dom'
import { api, upload, type Item } from '../host/api'
import { host as bridge, socket } from '../bridge'
import { useItemImage } from '../pictures'
import { EmptyState, LoadError, Spinner } from '../host/components/common'
import { reportClient, setLogSession } from '../host/errorReport'
import { useApp } from '../host/state'
import { getConsoles, knownConsoles, useConsoles, useSettingsHost } from './games/consoles'
import type { PlayHost, PrepareStatus, SessionInfo } from '../../Player'
import type { ProfileHost } from '../../Studio'
import type { Background, ControlsData, SaveControl } from '../../consoles'
import type { ControllerData, Profile } from '../../mapping'
import { type PlayStart, startQuery } from '../playStart'
import { joinedGame } from '../shell/invites'
import { Waiting } from '../Waiting'
import PadOnly from '../../PadOnly'
import { stopPath } from '../../saves'
import './games.css'

// Games: what the game pages share, and the page that holds the player (the `player` view and the `mapping` view
// draw these). The library and a game's own page are in games/.
// The player itself is the files at the top of web/ (Player.tsx), loaded only when a game is opened.

const GamePlayer = lazy(() => import('../../Player'))
const CorePicker = lazy(() => import('./games/CorePicker'))
// A game played with a standalone emulator has a player of its own: the start's `emulator`.
const EmulatorPlay = lazy(() => import('./games/EmulatorPlay'))

// chooseCore, for an administrator: the game menu's way to the core picker, drawn by this page over
// the player. It answers restart (start the game again on the new core, without resuming: a state
// from the old core won't load in it), later (the next start uses it) or none (nothing changed).
export type CoreChoiceAnswer = 'restart' | 'later' | 'none'
type HostWithCores = PlayHost & { chooseCore?: () => Promise<CoreChoiceAnswer> }
const Controllers = lazy(() => import('../../Player').then((m) => ({ default: m.ControllersPage })))

const M = '/modules/wittyplay'

// Controller profiles and the background, through the same routes a TV app uses.
const profileHost: ProfileHost = {
  list: () => api.get<Profile[]>(`${M}/game-profiles`),
  create: (p) => api.post<Profile>(`${M}/game-profiles`, p),
  update: (id, p) => api.put<Profile>(`${M}/game-profiles/${id}`, p),
  remove: async (id) => { await api.del(`${M}/game-profiles/${id}`) },
  copy: (id) => api.post<Profile>(`${M}/game-profiles/${id}/copy`),
  setActive: (id, active) => api.post<Profile>(`${M}/game-profiles/${id}/active`, { active }),
  // The route takes one `id` a profile and the bridge's query holds one value a key, so each is asked for and they're put together.
  exportFile: async (ids) => {
    const files = await Promise.all((ids?.length ? ids : [0]).map((id) => api.get<{ profiles: unknown[] }>(`${M}/game-profiles/export${id ? `?id=${id}` : ''}`)))
    return JSON.stringify({ ...files[0], profiles: files.flatMap((f) => f.profiles) }, null, 2)
  },
  importFile: (text) => upload('POST', `${M}/game-profiles/import`, new Blob([text], { type: 'application/json' })),
  // Which picture it is (`version`) is the server's to say: the route takes only how it's shown.
  setBackground: ({ fit, x, y, dim }) => api.put<Background>(`${M}/game-background`, { fit, x, y, dim }),
  uploadBackground: (f) => upload<Background>('PUT', `${M}/game-background/image`, f),
  removeBackground: () => api.del<Background>(`${M}/game-background`),
}

let knownControllers: Promise<ControllerData> | null = null
const getControllers = () => {
  if (!knownControllers) knownControllers = api.get<ControllerData>(`${M}/game-controllers`)
  knownControllers.catch(() => { knownControllers = null })
  return knownControllers
}

const consoleName = (id: string) => knownConsoles.get(id) || id.toUpperCase()

// The full-window page around the player, and the player's way to the module's routes. `start` is what opened the view.
// `onClose` and `onSettings` are the world's (../world), which the game is played inside: it goes back to where it was started.
export function GamePage({ start, onClose, onSettings }: { start: PlayStart; onClose?: () => void; onSettings?: () => void }) {
  const id = start.item
  const [opts, setOpts] = useState(start)
  // Starting the game again (a new core, safe mode, a seat that was lost) draws the player anew.
  const [run, setRun] = useState(0)
  const [it, setIt] = useState<Item | null>(null)
  const [err, setErr] = useState('')
  const [asked, setAsked] = useState(0)
  // Back to where this was opened from, before or after the game is known.
  const leave = () => { if (onClose) { onClose(); return } void bridge().navigate({ page: 'detail', params: { item: String(id) } }).catch(() => bridge().close()) }
  const waiting = <Waiting words="Opening the game…" onBack={leave} />
  const [choosing, setChoosing] = useState<{ answer: (a: CoreChoiceAnswer) => void } | null>(null)
  const { user } = useApp()
  const settingsHost = useSettingsHost(!!user?.isAdmin)
  const cover = useItemImage(it?.id, 'poster', 480)
  useEffect(() => { Promise.all([api.get<Item>(`/games/${id}`), getConsoles().then((l) => { for (const c of l) knownConsoles.set(c.id, c.short) }).catch(() => {})]).then(([i]) => setIt(i)).catch((e) => setErr(e.message)) }, [id, asked])
  // A seat in someone else's game (join, or invite accepted first: shell/invites.ts): the player streams
  // their session, and leaving gives up the seat rather than stopping their game.
  const joined = useMemo(() => joinedGame(startQuery(opts)), [opts])
  const host = useMemo<HostWithCores | null>(() => {
    if (!it) return null
    const seat = joined.join || joined.invite
    let seatSid = joined.join // an invite, once accepted, is this seat: starting again doesn't accept it twice
    return {
      ...settingsHost,
      itemId: it.id, title: it.title, consoleId: it.console || '', consoleName: consoleName(it.console || ''), resume: !!opts.resume, safeMode: !!opts.safe,
      startSlot: opts.slot, cover: cover || undefined,
      // An administrator installs a core where the cores are.
      openSettings: () => { if (onSettings) { onSettings(); return } void bridge().navigate({ page: 'wittyplay-store' }) },
      chooseCore: user?.isAdmin ? () => new Promise<CoreChoiceAnswer>((answer) => setChoosing({ answer })) : undefined,
      joined: !!seat,
      prepare: seat ? undefined : () => api.post<PrepareStatus>(`${M}/games/${it.id}/prepare`, {}),
      start: seat
        ? async () => {
          const sid = seatSid || (seatSid = (await api.post<{ sid: string }>(`${M}/games/online/invites/${encodeURIComponent(joined.invite!)}/accept`)).sid)
          const s = await api.get<SessionInfo>(`${M}/play/${encodeURIComponent(sid)}?client=browser`)
          setLogSession(s.id)
          return s
        }
        : (resume, safeMode) => api.post<SessionInfo>(`${M}/games/${it.id}/play`, { resume, safeMode, client: 'browser' }).then((s) => { setLogSession(s.id); return s }),
      report: (level, message) => reportClient({ level, kind: 'game', message, module: 'wittyplay' }),
      relaunch: ({ resume, safeMode }) => {
        if (seat) { setRun((n) => n + 1); return }
        setOpts((o) => ({ ...o, resume, safe: safeMode, slot: undefined }))
        setRun((n) => n + 1)
      },
      controls: (device) => api.get<ControlsData>(`${M}/consoles/${it.console}/controls?device=${encodeURIComponent(device)}&game=${it.id}`),
      controllers: getControllers, profiles: profileHost,
      saveControl: async (s: SaveControl) => { await api.put(`${M}/consoles/${it.console}/controls`, s) },
      stop: async (sid, save) => {
        setLogSession(null)
        // The route takes the word `me` for the one asking: the host gives a view no user number.
        if (seat) await api.del(`${M}/play/${encodeURIComponent(sid)}/seats/me`).catch(() => {})
        else await api.del(stopPath(sid, save))
      },
      // The stream, the same for every device: docs/CLIENTS.md.
      stream: (sid, hello, sdp) => api.post(`${M}/play/${encodeURIComponent(sid)}/stream`, { hello, sdp }),
      // The WebSocket of the stream, opened by the host as the person (api.json openPlayStreamSocket).
      openStream: (sid) => socket('openPlayStreamSocket', { path: { sid } }),
      action: (sid, type, slot, on, extra) => api.post(`${M}/play/${encodeURIComponent(sid)}/action`, { type, slot: slot ?? 0, on: !!on, ...extra }),
      // A game always closes to its own page in the app, wherever it was started.
      close: leave,
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [it, settingsHost, user?.isAdmin, joined, opts.resume, opts.safe, opts.slot, cover])
  if (err) return <div className="wp-page-error" role="alert"><LoadError what="This game" onRetry={() => { setErr(''); setAsked((n) => n + 1) }} /><p className="muted">{err}</p><button type="button" className="btn" onClick={leave}>Back</button></div>
  if (!host) return waiting
  if (opts.emulator && it) return <Suspense fallback={waiting}><EmulatorPlay it={it} emulator={opts.emulator} onClose={host.close} /></Suspense>
  return (
    <>
      {opts.pad && host.joined
        ? <PadOnly host={host} onPicture={() => setOpts((o) => ({ ...o, pad: false }))} />
        : <Suspense fallback={waiting}><GamePlayer key={run} host={host} /></Suspense>}
      {choosing && it && (
        <Suspense fallback={null}>
          <CorePicker scope={{ kind: 'game', itemId: it.id, title: it.title, consoleShort: consoleName(it.console || '') }} playing
            onClose={(picked) => { choosing.answer(!picked ? 'none' : picked.restart ? 'restart' : 'later'); setChoosing(null) }} />
        </Suspense>
      )}
    </>
  )
}

// Choosing buttons by pressing them, and the touch layout editor, on a page of their own: the game menu has the same ones. Who is on
// which player, the list of profiles and the background are the app's own pages.
export function MappingScreen({ initial, onClose }: { initial?: string; onClose?: () => void }) {
  const leave = () => { if (onClose) onClose(); else void bridge().close() }
  const [params, setParams] = useSearchParams()
  const { list, error, retry } = useConsoles()
  const consoles = useMemo(() => list || [], [list])
  const consoleId = params.get('console') || initial || consoles.find((c) => c.ready)?.id || consoles[0]?.id || ''
  const controls = useMemo(() => (id: string, device: string) => api.get<ControlsData>(`${M}/consoles/${encodeURIComponent(id)}/controls?device=${encodeURIComponent(device)}`), [])
  if (!consoleId) return (
    <>
      <h1 className="sr-only">Choose buttons by pressing them</h1>
      {error ? <LoadError what="The consoles" onRetry={retry} />
        : list ? <EmptyState title="No consoles yet" text="Consoles appear here once your library has games for them." action={<button type="button" className="btn" onClick={leave}>Back</button>} />
          : <Spinner />}
    </>
  )
  return (
    <Suspense fallback={<Spinner />}>
      <h1 className="sr-only">Choose buttons by pressing them</h1>
      <Controllers profiles={profileHost} controls={controls} controllers={getControllers} consoles={consoles} consoleId={consoleId}
        onConsole={(id: string) => setParams({ console: id }, { replace: true })} saveControl={async (id: string, s: SaveControl) => { await api.put(`${M}/consoles/${id}/controls`, s) }}
        onProfiles={() => { void bridge().navigate({ page: 'wittyplay-profiles' }) }} onClose={leave} />
    </Suspense>
  )
}
