// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the old pages sent to the server's client-log. A view has no such route (the host keeps its own log), so a report goes to
// the console, once per message, and a session id is kept only to say which game it was about.
export type ClientReport = { level: string; kind?: string; message: string; module?: string; [k: string]: unknown }

let session: string | null = null
const said = new Set<string>()

export function setLogSession(id: string | null) { session = id || null }
export function reportClient(r: ClientReport) {
  const key = r.level + r.message
  if (said.has(key)) return
  if (said.size > 200) said.clear()
  said.add(key)
  const line = [r.kind, session && 'session ' + session, r.message].filter(Boolean).join(': ')
  if (r.level === 'error') console.error(line); else console.warn(line)
}
