// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The controllers of a game that's shown through its own desktop. The desktop's connection has no controllers in it, so
// they go beside it, to the program that presses the emulator's keys. Nothing is opened until one is used.
import type { ControlsData } from './consoles'

/** Controls with nothing on the keyboard, which the desktop takes for itself. */
export const padsOnly = (c: ControlsData): ControlsData => ({
  ...c,
  defaults: { ...c.defaults, keyboard: {}, remote: {} },
  saved: { ...c.saved, keyboard: null },
  profiles: c.profiles.filter((p) => p.kind !== 'keyboard'),
})

const AGAIN_MS = 1000
const pressed = (m: Uint8Array) => m.subarray(1).some((b) => b !== 0)

export class Pads {
  private ws: WebSocket | null = null
  private opening = false
  private next = 0
  private closed = false
  constructor(private open: () => Promise<WebSocket>, private now = () => performance.now()) {}

  /** Passes on how one player's controller stands. The first thing pressed opens the way, and goes once it's open. */
  send(msg: Uint8Array) {
    if (this.ws) {
      if (this.ws.readyState === WebSocket.OPEN) this.ws.send(msg as Uint8Array<ArrayBuffer>)
      return
    }
    if (this.closed || this.opening || this.now() < this.next || !pressed(msg)) return
    this.opening = true
    const first = msg.slice()
    this.open().then((ws) => {
      this.opening = false
      if (this.closed) { ws.close(); return }
      this.ws = ws
      const ready = () => ws.send(first)
      if (ws.readyState === WebSocket.OPEN) ready()
      else ws.addEventListener('open', ready, { once: true })
      ws.addEventListener('close', () => { if (this.ws === ws) { this.ws = null; this.next = this.now() + AGAIN_MS } })
    }, () => { this.opening = false; this.next = this.now() + AGAIN_MS })
  }

  close() {
    this.closed = true
    this.ws?.close()
    this.ws = null
  }
}
