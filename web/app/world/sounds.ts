// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The menus' own small sounds, made on the spot. Off until the person turns them on.
let ctx: AudioContext | null = null
const NOTES = { move: [[660, 0, 0.035]], ok: [[660, 0, 0.05], [990, 0.05, 0.08]], back: [[520, 0, 0.05], [390, 0.05, 0.07]] } as const
export function blip(kind: keyof typeof NOTES) {
  try {
    ctx ??= new AudioContext()
    if (ctx.state === 'suspended') void ctx.resume()
    for (const [hz, at, long] of NOTES[kind]) {
      const o = ctx.createOscillator(), g = ctx.createGain(), t = ctx.currentTime + at
      o.type = 'triangle'; o.frequency.value = hz
      g.gain.setValueAtTime(0.05, t); g.gain.exponentialRampToValueAtTime(0.0001, t + long)
      o.connect(g).connect(ctx.destination); o.start(t); o.stop(t + long)
    }
  } catch { /* a browser without sound */ }
}
