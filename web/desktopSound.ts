// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The sound of an emulator shown through its own desktop, whose picture has none: a socket of its own beside it. The
// server encodes sound only while that socket is open, so it is open only while someone can hear it.
import { DESKTOP_AGAIN_MS } from './emulator'
import { Sound } from './sound'

export type SoundAs = 'opus' | 'pcm'

// How long a browser gets to let the sound start before the person is asked for a press.
const BLOCKED_MS = 400

export class DesktopSound {
  /** The browser waits for a press on the page before it plays anything (true), or no longer does. */
  onBlocked?: (blocked: boolean) => void
  private on = false
  private ws: WebSocket | null = null
  // Goes up with every start and stop, so that what was begun before is known to be stale.
  private turn = 0
  private wait = 0
  private asking = 0

  constructor(private open: (as: SoundAs) => Promise<WebSocket>, private out = new Sound()) {
    out.onChange = () => this.settle()
  }

  /** Whether the sound is wanted: the game is on the page, not paused, and not muted. */
  set(on: boolean) {
    if (on === this.on) return
    this.on = on
    window.clearTimeout(this.asking)
    if (on) {
      this.out.unmute()
      this.asking = window.setTimeout(() => { if (this.on && !this.out.running) this.onBlocked?.(true) }, BLOCKED_MS)
    } else {
      this.out.rest()
      this.onBlocked?.(false)
    }
    this.settle()
  }

  setVolume(volume: number) { this.out.setVolume(volume, false) }

  /** For a press on the page, which is what the browser waits for. */
  unmute() { if (this.on) this.out.unmute() }

  private settle() {
    const now = this.on && this.out.running
    if (now) this.onBlocked?.(false)
    if (now === this.turn % 2 > 0) return
    const turn = ++this.turn
    if (now) void this.connect(turn, DESKTOP_AGAIN_MS)
    else this.drop()
  }

  private drop() {
    window.clearTimeout(this.wait)
    this.ws?.close()
    this.ws = null
  }

  private async connect(turn: number, tries: number[]): Promise<void> {
    if (!tries.length) return
    await new Promise((r) => { this.wait = window.setTimeout(r, tries[0]) })
    let after = tries.slice(1)
    const again = () => { if (turn === this.turn) { this.ws = null; void this.connect(turn, after) } }
    if (turn !== this.turn) return
    let ws: WebSocket
    try {
      const opus = await this.out.ready()
      if (turn !== this.turn) return
      ws = await this.open(opus ? 'opus' : 'pcm')
    } catch { return again() }
    if (turn !== this.turn) { ws.close(); return }
    this.ws = ws
    ws.binaryType = 'arraybuffer'
    ws.addEventListener('message', (e) => {
      if (turn !== this.turn) return
      // The module's own words are that the game is over, which the desktop's connection says too.
      if (typeof e.data === 'string') { after = []; return }
      after = DESKTOP_AGAIN_MS
      this.out.take(e.data)
    })
    ws.addEventListener('close', again)
    if (ws.readyState === WebSocket.CLOSED) again()
  }

  close() {
    this.on = false
    this.turn += 2 - (this.turn % 2)
    window.clearTimeout(this.asking)
    this.drop()
    this.onBlocked = undefined
    this.out.close()
  }
}
