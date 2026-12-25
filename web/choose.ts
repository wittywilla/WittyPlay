// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// Which way of getting the picture to start with, and when to try the other. Nobody has to know
// either: at home the server's own socket is the quicker, but it waits for every lost piece, which
// on a poor network shows as hitches; WebRTC skips them and carries on.

import type { TransportKind } from './transport'

/** Whether the server is on this network: by its address, which is all a page can know. */
export function atHome(host: string): boolean {
  const h = host.replace(/^\[|\]$/g, '').toLowerCase()
  if (!h) return false
  if (h === 'localhost' || h === '::1' || /\.(local|lan|home\.arpa)$/.test(h)) return true
  if (/^(127\.|10\.|192\.168\.|169\.254\.|172\.(1[6-9]|2\d|3[01])\.)/.test(h)) return true
  if (/^f[cd][0-9a-f]{2}:|^fe80:/.test(h)) return true
  return !h.includes('.') && !h.includes(':') // a machine's bare name
}

/** The ways to try, in order. `before` is the one that worked better here last time. */
export function order(able: TransportKind[], home: boolean, before?: TransportKind | ''): TransportKind[] {
  const first = before || (home ? 'ws-h264' : 'webrtc')
  return able.includes(first) ? [first, ...able.filter((k) => k !== first)] : able
}

/** The one to change to from this, when its picture hitches. */
export const otherThan = (kind: TransportKind, able: TransportKind[]): TransportKind | undefined =>
  (kind === 'webrtc' ? ['ws-h264' as const] : kind.startsWith('ws-') ? ['webrtc' as const] : []).find((k) => able.includes(k))

const WINDOW_MS = 10000
const GAP_MS = 150
const HITCHES = 4
const FLOWING = 30 // pictures in the second before, for a gap to be a hitch and not a still screen

/**
 * Watches the pictures shown. Give it the running count every 50 ms or so; true once a moving
 * picture has stopped short often enough to be worth another way of connecting.
 */
export class Hitches {
  private seen: { at: number; count: number }[] = []
  private hitches: number[] = []
  private changed = 0
  private counted = false

  /** Forgets what it saw, for a pause, a menu or a hidden page. */
  reset() { this.seen = []; this.changed = 0; this.counted = false }

  add(at: number, count: number): boolean {
    const last = this.seen[this.seen.length - 1]
    if (!last || count !== last.count) {
      this.changed = at
      this.counted = false
      this.seen.push({ at, count })
    } else if (!this.counted && at - this.changed > GAP_MS) {
      const before = this.seen.find((s) => s.at >= this.changed - 1000)
      if (before && last.count - before.count >= FLOWING) this.hitches.push(at)
      this.counted = true
    }
    while (this.seen.length && at - this.seen[0].at > 2000 && this.seen.length > 1) this.seen.shift()
    this.hitches = this.hitches.filter((t) => at - t < WINDOW_MS)
    return this.hitches.length >= HITCHES
  }
}
