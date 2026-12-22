// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useCallback, useSyncExternalStore } from 'react'

// What a person has chosen for themselves. The host keeps it (witty.storage), for this person and
// this module: every view of WittyPlay reads the same choices, on every device of theirs. A view's
// choices are read once, before it draws (openChoices, in boot), and written as they are made.
// A value is at most 64 KB and all of them together 1 MB: going over keeps the choice for this
// visit only, and says so.

export type ChoiceStore = {
  get: (key: string) => Promise<unknown>
  set: (key: string, value: unknown) => Promise<unknown>
  remove: (key: string) => Promise<unknown>
  keys: () => Promise<string[]>
}

const held = new Map<string, unknown>()
const listeners = new Set<() => void>()
const tell = () => listeners.forEach((l) => l())
let store: ChoiceStore | null = null
let kind = 'web'
let failed: (why: unknown) => void = () => {}
const writing = new Map<string, Promise<void>>() // the last write of each key that has not ended
const waiting = new Set<string>() // keys whose next write has not been sent

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

/** A key of its own for each kind of device (phone, tv, ...), for a choice about the screen or the controls in hand. */
export const forDevice = (key: string) => `${key}@${kind}`

/** The kind of device this view is on (hello.device). */
export const deviceKind = () => kind

/** Reads the person's choices from the host. `onFail` hears of a choice the host did not keep. */
export async function openChoices(s: ChoiceStore, device: string, onFail: (why: unknown) => void = () => {}): Promise<void> {
  store = s
  kind = device || 'web'
  failed = onFail
  held.clear()
  await refreshChoices()
}

/** Reads them again: another view may have changed them. A choice still on its way to the host is left as it is. */
export async function refreshChoices(): Promise<void> {
  const s = store
  if (!s) return
  const keys = await s.keys()
  const got = await Promise.all(keys.map(async (k) => [k, await s.get(k)] as const))
  if (s !== store) return
  let changed = false
  for (const [k, v] of got) {
    if (writing.has(k) || v === null || v === undefined || same(held.get(k), v)) continue
    held.set(k, v)
    changed = true
  }
  for (const k of [...held.keys()]) if (!writing.has(k) && !keys.includes(k)) { held.delete(k); changed = true }
  if (changed) tell()
}

// Sends a key's value as it is when its turn comes, so many changes in a row are few writes.
function write(key: string): Promise<void> {
  const s = store
  if (!s) return Promise.resolve()
  const before = writing.get(key)
  if (before && waiting.has(key)) return before
  const send = () => {
    waiting.delete(key)
    const v = held.get(key)
    return v === undefined ? s.remove(key) : s.set(key, v)
  }
  const sent: Promise<unknown> = before ? (waiting.add(key), before.then(send)) : send()
  const done: Promise<void> = sent.then(() => {}, (e) => failed(e)).then(() => { if (writing.get(key) === done) writing.delete(key) })
  writing.set(key, done)
  return done
}

/** Keeps a choice; null or undefined forgets it. */
export function setUserPref(key: string, value: unknown): Promise<void> {
  const next = value === null || value === undefined ? undefined : (JSON.parse(JSON.stringify(value)) as unknown)
  if (same(held.get(key), next)) return writing.get(key) ?? Promise.resolve()
  if (next === undefined) held.delete(key); else held.set(key, next)
  tell()
  return write(key)
}

export function getUserPref<T>(key: string, fallback: T): T {
  const v = held.get(key)
  return v === undefined ? fallback : (v as T)
}

const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }

export function useUserPref<T>(key: string, fallback: T): [T, (v: T | null) => Promise<void>] {
  const v = useSyncExternalStore(subscribe, () => held.get(key))
  const set = useCallback((next: T | null) => setUserPref(key, next), [key])
  return [v === undefined ? fallback : (v as T), set]
}
