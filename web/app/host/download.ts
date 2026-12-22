// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Saving a file for the person looking. A view's frame can't download anything itself, so the host does
// (witty.save): it asks where the file goes. What the page made (a clip, an export) is handed over as it is,
// at most 64 MB; what a route of the module's makes (a save state, a battery save) is named by its operation,
// and the host streams it to disk. Both answer whether it was saved (false: the person said no), and fail
// with the host's words.
import { resolve } from '../api'
import { host } from '../bridge'

/** A name the host takes: no folder, none of the characters it forbids, 1 to 120 characters, its ending kept. */
export function safeName(name: string): string {
  const clean = name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_').trim()
  if (!clean || clean === '.' || clean === '..') return 'file'
  if (clean.length <= 120) return clean
  const end = /\.[\w.]{1,20}$/.exec(clean)?.[0] ?? ''
  return clean.slice(0, 120 - end.length) + end
}

// The host takes a media type with no parameters but a charset of utf-8.
const mediaType = (type: string) => {
  const [base, ...more] = type.toLowerCase().split(';').map((s) => s.trim())
  if (!/^[a-z]+\/[a-z0-9.+-]+$/.test(base)) return 'application/octet-stream'
  return more.includes('charset=utf-8') ? `${base}; charset=utf-8` : base
}

/** Saves a file the page made. */
export async function saveData(name: string, type: string, data: string | Blob | ArrayBuffer): Promise<boolean> {
  return (await host().save({ name: safeName(name), type: mediaType(type), data })).saved
}

/** Saves what a GET route of the module's answers, by the route's path (as api.get takes it). */
export async function saveRoute(name: string, type: string, path: string): Promise<boolean> {
  const r = resolve('GET', path)
  if (!r) throw new Error(`GET ${path} is not a route this module has.`)
  const file = {
    name: safeName(name),
    type: mediaType(type),
    operationId: r.op,
    ...(Object.keys(r.path).length && { path: r.path }),
    ...(Object.keys(r.query).length && { query: r.query }),
  }
  // The bridge's types don't know this form of save yet (view-bridge.json and every host do).
  return (await host().save(file as unknown as Parameters<ReturnType<typeof host>['save']>[0])).saved
}
