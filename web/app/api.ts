// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// WittyPlay's own routes (api.json), as the pages call them. The pages keep calling a route by its method and
// path (api.get('/modules/wittyplay/games/12/saves')); this finds the operationId in the table made from api.json
// (operations.ts) and asks the host to make that call over the view bridge (witty.call). A page holds no token.
//
// Routes the module doesn't own yet (a library's scan, a game's edit and artwork, the people, the secrets) are PENDING: they
// go out as the operationIds named here, and docs/port/web.md lists the api.json entries they need.
import { call, type Query } from './bridge'
import { OPERATIONS } from './operations'

/** An error of a call, as the old api's ApiError: a message, the HTTP status and the problem code. */
export class ApiError extends Error {
  status: number
  code: string
  constructor(message: string, status = 0, code = '') {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
  }
}

/** Routes the pages call that api.json doesn't document yet: [method, the old path, the operationId they need]. */
export const PENDING: readonly (readonly [string, string, string])[] = [
  ['GET', '/libraries/{id}/scan', 'getGamesLibraryScan'],
  ['POST', '/libraries/{id}/scan', 'startGamesLibraryScan'],
  ['PUT', '/items/{id}', 'putGame'],
  ['GET', '/items/{id}/artwork', 'listGameArtwork'],
  ['GET', '/users', 'listGameUsers'],
  ['PUT', '/secrets/{name}', 'putGameSecret'],
]

type Route = { method: string; op: string; names: string[]; re: RegExp; rank: number }

const compile = ([method, path, op]: readonly [string, string, string]): Route => {
  const names: string[] = []
  const src = path
    .split('/')
    .map((seg) => {
      const m = /^\{(\w+)(\.\.\.)?\}$/.exec(seg)
      if (!m) return seg.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
      names.push(m[1])
      return m[2] ? '(.+)' : '([^/]+)'
    })
    .join('/')
  // A literal segment beats a parameter: /games/playing before /games/{id}.
  const rank = path.split('/').filter((s) => s && !s.startsWith('{')).length * 10 - names.length
  return { method, op, names, re: new RegExp('^' + src + '$'), rank }
}

const routes: Route[] = [...OPERATIONS, ...PENDING].map(compile).sort((a, b) => b.rank - a.rank)

/** The prefixes the old pages put before a module route. */
// The module names its own routes with the server's current prefix (/api/v2/…, the Rust ROUTE_BASE); the pages' own use /v1.
const PREFIX = /^(?:\/api)?(?:\/v[12])?(?:\/modules\/wittyplay)?/

/** Finds the operation of a method and path (with or without a query), and the path's parameters. */
export function resolve(method: string, raw: string): { op: string; path: Record<string, string>; query: Query } | null {
  const [pathname, qs = ''] = raw.split('?', 2)
  const clean = pathname.replace(PREFIX, '') || '/'
  const query: Query = {}
  for (const [k, v] of new URLSearchParams(qs)) query[k] = k in query ? `${query[k]},${v}` : v
  for (const r of routes) {
    if (r.method !== method.toUpperCase()) continue
    const m = r.re.exec(clean)
    if (!m) continue
    const path: Record<string, string> = {}
    r.names.forEach((n, i) => { path[n] = decodeURIComponent(m[i + 1]) })
    return { op: r.op, path, query }
  }
  return null
}

const asError = (e: unknown) => {
  const x = e as { message?: string; problem?: { code?: string; status?: number } }
  return new ApiError(x?.message || 'Something went wrong.', x?.problem?.status ?? 0, x?.problem?.code ?? '')
}

async function send<T>(method: string, path: string, body?: unknown): Promise<T> {
  const r = resolve(method, path)
  if (!r) throw new ApiError(`${method} ${path} is not a route this module has.`, 404, 'no-route')
  try {
    return (await call(r.op, { path: r.path, ...(Object.keys(r.query).length && { query: r.query }), ...(body !== undefined && { body }) })) as T
  } catch (e) {
    throw asError(e)
  }
}

/** The calls of the old api, by method and path. */
export const api = {
  get: <T = unknown>(path: string) => send<T>('GET', path),
  post: <T = unknown>(path: string, body?: unknown) => send<T>('POST', path, body),
  put: <T = unknown>(path: string, body?: unknown) => send<T>('PUT', path, body),
  patch: <T = unknown>(path: string, body?: unknown) => send<T>('PATCH', path, body),
  del: <T = unknown>(path: string, body?: unknown) => send<T>('DELETE', path, body),
}

/** What a route that answers bytes gives a view: the host has no bytes in JSON-RPC, so the module's route answers this. */
export type Bytes = { contentType: string; base64: string } | { url: string }

const blobs = new Map<string, Promise<string>>()
const BLOB_CAP = 96

/** The address of a module route that answers a picture or a file, as an address a view may load (a blob: URL). */
export function binaryUrl(path: string, version?: string | number): Promise<string> {
  const key = version === undefined ? path : `${path}#${version}`
  const have = blobs.get(key)
  if (have) return have
  const p = send<Bytes>('GET', path).then((b) => {
    if ('url' in b && b.url) return b.url
    const { contentType, base64 } = b as { contentType: string; base64: string }
    const bin = atob(base64)
    const bytes = new Uint8Array(bin.length)
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i)
    return URL.createObjectURL(new Blob([bytes], { type: contentType || 'application/octet-stream' }))
  })
  p.catch(() => blobs.delete(key))
  blobs.set(key, p)
  if (blobs.size > BLOB_CAP) {
    const [first] = blobs.keys()
    const old = blobs.get(first)
    blobs.delete(first)
    void old?.then((u) => { if (u.startsWith('blob:')) URL.revokeObjectURL(u) }, () => {})
  }
  return p
}

/** Forgets a picture the module changed (a save's thumbnail, the background), so the next ask is fresh. */
export function forgetBinary(prefix: string) {
  for (const k of [...blobs.keys()]) if (k.startsWith(prefix)) blobs.delete(k)
}

/**
 * A request body of one file (a picture, a save, a core): the bridge's call takes the File or Blob as `body` for a
 * route whose api.json requestBody is application/octet-stream. One file per call, no multipart.
 */
export function upload<T = unknown>(method: string, path: string, body: Blob | ArrayBuffer): Promise<T> {
  return send<T>(method, path, body)
}
