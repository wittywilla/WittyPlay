// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useMemo, useState } from 'react'
import { api, upload } from '../../host/api'
import type { GameConsole } from '../../gameTypes'
import { requestVia } from './hostRequest'
import type { SettingsHost } from '../../../settings'

// What other pages need from games: the list of consoles, and the settings screen. The page that
// holds the player is Games.tsx, loaded only when a game is opened, and this keeps it that way.

// How the module's settings screens reach the API.
export const useSettingsHost = (isAdmin: boolean) => useMemo<SettingsHost>(() => ({
  isAdmin,
  upload: (method, path, body) => upload(method, path, body),
  request: requestVia(api),
}), [isAdmin])

let consolesCache: Promise<GameConsole[]> | null = null
export const getConsoles = (fresh = false): Promise<GameConsole[]> => {
  if (!consolesCache || fresh) {
    // A failure isn't kept: the next one to ask asks again.
    const asked = api.get<GameConsole[]>('/modules/wittyplay/games/consoles')
    consolesCache = asked
    asked.catch(() => { if (consolesCache === asked) consolesCache = null })
  }
  return consolesCache
}

export const knownConsoles = new Map<string, string>()

export function useConsoles() {
  const [list, setList] = useState<GameConsole[]>([])
  useEffect(() => { getConsoles().then((l) => { for (const c of l) knownConsoles.set(c.id, c.short); setList(l) }).catch(() => {}) }, [])
  return list
}
