// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { DOWN, LEFT, RIGHT, UP, type Control, type ControlsData, type Layout, type Orientation, type Shape, type Spot } from './consoles'

// On-screen controls. Layouts come from the server, and all numbers in them are
// fractions of the play area, so a layout survives a change of window size. What
// is left here is what only a touch screen needs: turning fingers into buttons.

export function layoutFor(c: ControlsData, s: Shape): Layout {
  return { ...c.defaults.touch[orientationOf(s)], ...(c.saved.layouts[s]?.controls || {}) }
}

export const orientationOf = (s: Shape): Orientation => (s.endsWith('-portrait') ? 'portrait' : 'landscape')

// Which shape of screen this is: a television, one worked with a mouse, or a touch screen, which is a
// phone's when its shorter side is narrow.
export function shapeFor(w: number, h: number, touch: boolean, tv: boolean): Shape {
  if (tv) return 'tv'
  if (!touch) return 'desktop'
  return `${Math.min(w, h) < 600 ? 'phone' : 'tablet'}-${h >= w ? 'portrait' : 'landscape'}`
}

/** A thing placed by its spot, kept wholly on the screen: at 0 its near edge is at the edge, at 1 its far one. */
export const placed = (s?: Spot): { left: string; top: string; right: 'auto'; insetInlineEnd: 'auto'; transform: string } | undefined =>
  s && { left: `${s.x * 100}%`, top: `${s.y * 100}%`, right: 'auto', insetInlineEnd: 'auto', transform: `translate(${-s.x * 100}%, ${-s.y * 100}%)` }

export const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v))

// Which directions a point on the D-pad means. The centre is a dead zone, and the
// corners are diagonals.
export function dpadMask(dx: number, dy: number): number {
  const dist = Math.hypot(dx, dy)
  if (dist < 0.18) return 0
  const a = Math.atan2(dy, dx) // -PI..PI, 0 is right, clockwise on screen
  const sector = Math.round(a / (Math.PI / 4)) // -4..4
  switch (sector) {
    case 0: return 1 << RIGHT
    case 1: return (1 << RIGHT) | (1 << DOWN)
    case 2: return 1 << DOWN
    case 3: return (1 << DOWN) | (1 << LEFT)
    case 4: case -4: return 1 << LEFT
    case -3: return (1 << LEFT) | (1 << UP)
    case -2: return 1 << UP
    case -1: return (1 << UP) | (1 << RIGHT)
  }
  return 0
}

export type Rect = { w: number; h: number }

// A control that's an analog stick: one of its own, or a D-pad on a console that steers
// with its stick.
export const isStick = (c: Control) => c.kind === 'stick' || !!c.stick

const STICK_DEAD = 0.12
// However small a button is drawn, a finger reaches it from this far off its centre (a 44 px target).
const MIN_REACH = 22

function stickOf(controls: Control[], layout: Layout, r: Rect) {
  const unit = Math.min(r.w, r.h)
  for (const c of controls) {
    if (!isStick(c)) continue
    const p = layout[c.key]
    if (p && !p.hidden) return { cx: p.x * r.w, cy: p.y * r.h, half: (p.size * unit) / 2 }
  }
  return null
}

// Whether a finger coming down here takes hold of the stick. It keeps hold wherever it
// goes until it lifts, as a thumb does, and presses nothing else on the way.
export function onStick(pt: { x: number; y: number }, controls: Control[], layout: Layout, r: Rect): boolean {
  const s = stickOf(controls, layout, r)
  return !!s && Math.hypot(pt.x - s.cx, pt.y - s.cy) <= s.half * 1.1
}

// How far the finger holding the stick pushes it, -1 to 1 each way, with the same round
// dead zone a real one has.
export function touchStick(pt: { x: number; y: number } | null, controls: Control[], layout: Layout, r: Rect): { x: number; y: number } {
  const s = pt && stickOf(controls, layout, r)
  if (!pt || !s) return { x: 0, y: 0 }
  const dx = (pt.x - s.cx) / s.half, dy = (pt.y - s.cy) / s.half
  const mag = Math.hypot(dx, dy)
  if (mag < STICK_DEAD) return { x: 0, y: 0 }
  const scale = (Math.min(1, mag) - STICK_DEAD) / (1 - STICK_DEAD) / mag
  return { x: dx * scale, y: dy * scale }
}

// The mask for a set of finger positions, in pixels within the play area. A finger
// counts for a button slightly larger than it looks, and a finger between two close
// buttons presses both, which is how people press them together on real pads.
export function touchMask(points: { x: number; y: number }[], controls: Control[], layout: Layout, r: Rect): number {
  const unit = Math.min(r.w, r.h)
  let mask = 0
  for (const pt of points) {
    for (const c of controls) {
      const p = layout[c.key]
      if (!p || p.hidden || isStick(c)) continue
      const cx = p.x * r.w, cy = p.y * r.h
      const half = (p.size * unit) / 2
      if (c.kind === 'dpad') {
        const dx = (pt.x - cx) / half, dy = (pt.y - cy) / half
        if (Math.hypot(dx, dy) <= 1.35) mask |= dpadMask(dx, dy)
      } else if (Math.hypot(pt.x - cx, pt.y - cy) <= Math.max(half * 1.18, MIN_REACH)) {
        mask |= 1 << c.id
      }
    }
  }
  return mask
}
