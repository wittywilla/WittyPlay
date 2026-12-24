// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// This device's movement, sent to a game that reads it (docs/CLIENTS.md, Motion). Nothing is
// listened to unless a game asks and this device holds that player.

export type Want = { port: number; accel: boolean; gyro: boolean; hz: number }
type Three = [number, number, number]

const G = 9.80665
const int16 = (v: number) => Math.max(-32768, Math.min(32767, Math.round(v)))

/** A reading in the device's own axes, turned to the screen's: `angle` is how far the screen is turned, in degrees. */
export function turned([x, y, z]: Three, angle: number): Three {
  const a = (angle * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a)
  return [x * c - y * s, x * s + y * c, z]
}

/** One player's motion: acceleration in m/s², turning in degrees a second, X right, Y up, Z towards the player. */
export function motionMessage(port: number, accel: Three, gyro: Three): Uint8Array {
  const msg = new Uint8Array(14)
  msg[0] = 0xe1
  msg[1] = port
  const v = new DataView(msg.buffer)
  accel.forEach((a, i) => v.setInt16(2 + i * 2, int16((a / G) * 4096), true))
  gyro.forEach((g, i) => v.setInt16(8 + i * 2, int16(g * 16), true))
  return msg
}

/** A browser that asks the person before it says how the device moves. */
type Asking = { requestPermission?: () => Promise<'granted' | 'denied'> }
const asking = () => (typeof DeviceMotionEvent === 'undefined' ? undefined : (DeviceMotionEvent as unknown as Asking).requestPermission)

export class Motion {
  private wants = new Map<number, Want>()
  private last = new Map<number, number>()
  private listening = false
  private allowed = false
  private send: (msg: Uint8Array) => void = () => {}
  private ports: () => number[]
  /** Says whether the person has to be asked before motion can be read. */
  onAsk: (needed: boolean) => void = () => {}

  constructor(ports: () => number[]) { this.ports = ports }

  setSender(send: (msg: Uint8Array) => void) { this.send = send }

  /** What the game reads of one player now; neither sensor means it stopped. */
  want(w: Want) {
    if (w.accel || w.gyro) this.wants.set(w.port, w)
    else this.wants.delete(w.port)
    this.update()
  }

  /** The players a new connection says the game reads. */
  reset(wants: Want[]) {
    this.wants = new Map(wants.map((w) => [w.port, w]))
    this.update()
  }

  /** Asks the person, which some browsers only allow as they press something. */
  async ask(): Promise<boolean> {
    try { this.allowed = (await asking()?.()) === 'granted' } catch { this.allowed = false }
    this.update()
    this.onAsk(false)
    return this.allowed
  }

  stop() {
    this.wants.clear()
    this.update()
  }

  private update() {
    if (typeof window === 'undefined' || typeof DeviceMotionEvent === 'undefined') return
    const needed = this.wants.size > 0
    if (needed && asking() && !this.allowed) { this.onAsk(true); return }
    this.onAsk(false)
    if (needed === this.listening) return
    this.listening = needed
    if (needed) window.addEventListener('devicemotion', this.read)
    else window.removeEventListener('devicemotion', this.read)
  }

  private read = (e: DeviceMotionEvent) => {
    const a = e.accelerationIncludingGravity, r = e.rotationRate
    const angle = window.screen?.orientation?.angle ?? 0
    // Browsers that ask first also count gravity the other way up from the rest.
    const sign = asking() ? -1 : 1
    const accel = turned([sign * (a?.x || 0), sign * (a?.y || 0), sign * (a?.z || 0)], angle)
    const gyro = turned([r?.beta || 0, r?.gamma || 0, r?.alpha || 0], angle)
    const held = new Set(this.ports())
    const now = e.timeStamp
    for (const w of this.wants.values()) {
      if (!held.has(w.port) || now - (this.last.get(w.port) ?? -Infinity) < 1000 / (w.hz || 60) - 2) continue
      this.last.set(w.port, now)
      this.send(motionMessage(w.port, w.accel ? accel : [0, 0, 0], w.gyro ? gyro : [0, 0, 0]))
    }
  }
}
