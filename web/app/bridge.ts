// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The one connection to the host. A page holds no token: it asks over the view bridge (witty.js),
// and the host makes the call as the person looking.
import { connect } from '../witty.js'

export type Query = Record<string, string | number | boolean>
export type CallArgs = { path?: Record<string, string | number>; query?: Query; body?: unknown }
export type Host = Awaited<ReturnType<typeof connect>> & {
  /** Opens a socket of the module by its operationId (api.json `x-witty-socket`). */
  socket: (operation: string, args?: { path?: Record<string, string | number>; query?: Query }) => Promise<WebSocket>
}

let current: Host | null = null

/** Connects, and keeps the connection for the rest of the page. */
export async function start(): Promise<Host> {
  current = (await connect()) as Host
  return current
}

/** For tests: a stand-in for the host. */
export const useHost = (h: unknown) => { current = h as Host }

export const host = (): Host => {
  if (!current) throw new Error('The page is not connected to a host.')
  return current
}

/** Calls one of WittyPlay's own routes by its operation id. */
export const call = <T = unknown>(operation: string, o: CallArgs = {}): Promise<T> => host().call(operation, o) as Promise<T>

/** Opens a socket of the module: the stream viewer, the controller input, the desktop of a standalone emulator. */
export const socket = (operation: string, o: { path?: Record<string, string | number>; query?: Query } = {}): Promise<WebSocket> => host().socket(operation, o)

/** What the person sees of a failure. */
export const why = (e: unknown) => (e instanceof Error && e.message) || 'Something went wrong.'
