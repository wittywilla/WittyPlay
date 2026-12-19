// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useCallback, useSyncExternalStore } from 'react'

// What a person has chosen for themselves, kept on this device under a `wittyplay.` key. (The server's keeps it on the server;
// a view has no route for that, so a choice follows the person only on this device.)

const PREFIX = 'wittyplay.ui.'
const listeners = new Set<() => void>()
const tell = () => listeners.forEach((l) => l())
const mem = new Map<string, string>()

const read = (key: string): string | undefined => {
  try { return localStorage.getItem(PREFIX + key) ?? undefined } catch { return mem.get(key) }
}

export async function setUserPref(key: string, value: unknown): Promise<void> {
  try {
    if (value === null || value === undefined) localStorage.removeItem(PREFIX + key); else localStorage.setItem(PREFIX + key, JSON.stringify(value))
  } catch {
    if (value === null || value === undefined) mem.delete(key); else mem.set(key, JSON.stringify(value))
  }
  cache.delete(key)
  tell()
}

const cache = new Map<string, { raw: string | undefined; value: unknown }>()
const parsed = (key: string): unknown => {
  const raw = read(key)
  const hit = cache.get(key)
  if (hit && hit.raw === raw) return hit.value
  let value: unknown
  try { value = raw === undefined ? undefined : JSON.parse(raw) } catch { value = undefined }
  cache.set(key, { raw, value })
  return value
}

export function getUserPref<T>(key: string, fallback: T): T {
  const v = parsed(key)
  return v === undefined ? fallback : (v as T)
}

const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }

export function useUserPref<T>(key: string, fallback: T): [T, (v: T | null) => Promise<void>] {
  const v = useSyncExternalStore(subscribe, () => parsed(key))
  const set = useCallback((next: T | null) => setUserPref(key, next), [key])
  return [v === undefined ? fallback : (v as T), set]
}
