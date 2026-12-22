// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the pages ask of "the app": who is looking, the libraries, the server's name, and a toast. In a view the host answers hello
// (the person, language and theme) and nothing else, so this is built from that and from the module's own routes.
import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { host } from '../bridge'
import { api, type Library, type User } from './api'
import { AskHost } from './ui/Overlay'
import { toast as showToast, ToastHost, type ToastOptions } from './ui/Toast'

export type Hello = { person?: Omit<Partial<User>, 'id'> & { id?: string | number; admin?: boolean; role?: string }; params?: Record<string, unknown>; [k: string]: unknown }

export type AppState = {
  user: User | null
  libraries: Library[]
  refreshLibraries: () => Promise<void>
  /** The server's own name, drawn in the corner. A view is given none: the name of the product. */
  brandName: string
  brandColouring: string
  /** Where the modules' parts are in the host's own pages: none in a view, so these are never "on". */
  version: string
  loading: boolean
  /** Whether the view runs in a TV frame (?tv=1 on the view's address). */
  tv: boolean
}

const Ctx = createContext<AppState>(null!)
export const useApp = () => useContext(Ctx)
/** For a test that draws a part of a page without the app around it. */
export const AppContext = Ctx

const asUser = (p: Hello['person']): User | null => {
  if (!p) return null
  const id = Number(p.id ?? 0)
  const name = String(p.name ?? p.displayName ?? '')
  return { ...p, id, name, displayName: p.displayName, isAdmin: !!(p.isAdmin ?? p.admin ?? p.role === 'admin') } as User
}

export function AppProvider({ hello, children }: { hello?: Hello; children: ReactNode }) {
  const user = useMemo(() => asUser(hello?.person), [hello])
  const [libraries, setLibraries] = useState<Library[]>([])
  const [loading, setLoading] = useState(true)
  const refreshLibraries = useCallback(async () => {
    try { setLibraries(await api.get<Library[]>('/libraries')) } catch { setLibraries([]) } finally { setLoading(false) }
  }, [])
  useEffect(() => { void refreshLibraries() }, [refreshLibraries])
  const value = useMemo<AppState>(() => ({
    user, libraries, refreshLibraries, brandName: 'WittyPlay', brandColouring: 'auto', version: '', loading,
    tv: new URLSearchParams(location.search).get('tv') === '1',
  }), [user, libraries, refreshLibraries, loading])
  return (
    <Ctx.Provider value={value}>
      <div className="play-kit">{children}</div>
      <AskHost />
      <ToastHost />
    </Ctx.Provider>
  )
}

const TONES: Record<string, string> = { neutral: 'info', ok: 'ok', warn: 'warn', danger: 'danger', info: 'info' }

/**
 * A short message. Plain ones go to the host's own (witty.notify); one with an action (Undo) is drawn here, as the host's can't
 * carry a button. `tone` may be the second argument alone: toast('Saved', 'ok').
 */
export function toast(text: string, options?: ToastOptions | ToastOptions['tone']) {
  const o: ToastOptions = typeof options === 'string' ? { tone: options } : options ?? {}
  if (o.action) return showToast(text, o)
  try { void host().notify(text, TONES[o.tone ?? 'neutral'] ?? 'info').catch(() => showToast(text, o)) } catch { showToast(text, o) }
}
