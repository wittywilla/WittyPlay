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

/** How solid a button is drawn. Held upright nothing lies over the picture, so the usual see-through is solid there and the player's own counts from that. */
export const shownOpacity = (own: number, usual: number, tall: boolean) => (tall ? Math.min(1, own / (usual || 1)) : own)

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

/** What a control's size is a share of: the screen's shorter side, but no further than a large phone's, for a thumb is no larger on a tablet. */
export const unitOf = (r: Rect) => Math.min(r.w, r.h, 520)

// A control that's an analog stick: one of its own, or a D-pad on a console that steers
// with its stick.
export const isStick = (c: Control) => c.kind === 'stick' || !!c.stick

const STICK_DEAD = 0.12
// However small a button is drawn, a finger reaches it from this far off its centre (a 44 px target).
const MIN_REACH = 24

function stickOf(controls: Control[], layout: Layout, r: Rect) {
  const unit = unitOf(r)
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
  const unit = unitOf(r)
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
      } else if (c.kind === 'meta' || c.kind === 'shoulder'
        ? Math.abs(pt.x - cx) <= boxOf(c, p.size, unit).w / 2 + 4 && Math.abs(pt.y - cy) <= boxOf(c, p.size, unit).h / 2 + 4
        : Math.hypot(pt.x - cx, pt.y - cy) <= Math.max(half * 1.18, MIN_REACH)) {
        mask |= 1 << c.id
      }
    }
  }
  return mask
}

export type Hand = 'left' | 'right'

/** The box a control is drawn in, in pixels. Start and Select are never too small to read or to hit. */
export function boxOf(c: Control, size: number, unit: number): { w: number; h: number } {
  const px = size * unit
  if (c.kind === 'meta') return { w: Math.max(px, 84), h: Math.max(px * 0.55, 48) }
  // L and R are bars; a row of X, Y and Z above the main buttons is not.
  if (c.kind === 'shoulder') return { w: /^Z?[LR][123BT]?$/.test(c.label) ? Math.max(px * 2.3, 96) : Math.max(px, 48), h: Math.max(px * 0.62, 48) }
  const d = c.kind === 'face' ? Math.max(px, 48) : px
  return { w: d, h: d }
}

// Everything for one thumb: stacked in a column by that side, from the bottom up: Start and
// Select, the directions, the buttons, then the shoulders. Buttons of one group keep their places
// among themselves, so a diamond stays a diamond on either hand. What doesn't fit is made smaller.
export function oneHanded(usual: Layout, controls: Control[], r: Rect, hand: Hand): Layout {
  const unit = unitOf(r), tall = r.h >= r.w
  if (!unit) return usual
  const seen = controls.filter((c) => usual[c.key] && !usual[c.key].hidden)
  const cluster = (of: Control[]) => {
    if (!of.length) return null
    const boxes = of.map((c) => ({ c, x: usual[c.key].x * r.w, y: usual[c.key].y * r.h, ...boxOf(c, usual[c.key].size, unit) }))
    const left = Math.min(...boxes.map((b) => b.x - b.w / 2)), top = Math.min(...boxes.map((b) => b.y - b.h / 2))
    return { w: Math.max(...boxes.map((b) => b.x + b.w / 2)) - left, h: Math.max(...boxes.map((b) => b.y + b.h / 2)) - top, boxes: boxes.map((b) => ({ ...b, x: b.x - left, y: b.y - top })) }
  }
  // A row of things that stand apart on a pad, side by side.
  const row = (of: Control[], gap: number) => {
    if (!of.length) return null
    let x = 0
    const boxes = of.map((c) => { const b = boxOf(c, usual[c.key].size, unit); const at = { c, ...b, x: x + b.w / 2, y: b.h / 2 }; x += b.w + gap; return at })
    const h = Math.max(...boxes.map((b) => b.h))
    return { w: x - gap, h, boxes: boxes.map((b) => ({ ...b, y: h / 2 })) }
  }
  const isC = (c: Control) => /^C /.test(c.label)
  const shoulders = seen.filter((c) => c.kind === 'shoulder')
  const stack = [
    row(seen.filter((c) => c.kind === 'meta'), 14),
    row(seen.filter((c) => c.kind === 'dpad' || isStick(c)), 10),
    cluster(seen.filter((c) => c.kind === 'face' && !isC(c))),
    cluster(seen.filter(isC)),
    row(shoulders.slice(0, 3), 10),
    row(shoulders.slice(3), 10),
  ].filter((g) => g !== null)
  const edge = 14, gap = 14
  const room = tall ? r.h * 0.48 - edge : r.h - edge * 2
  const total = stack.reduce((n, g) => n + g.h + gap, -gap)
  const widest = Math.max(...stack.map((g) => g.w))
  const k = Math.min(1, room / total, (r.w - edge * 2) / widest)
  const column = hand === 'right' ? r.w - edge - (widest * k) / 2 : edge + (widest * k) / 2
  const out: Layout = { ...usual }
  let bottom = r.h - edge
  for (const g of stack) {
    // Start and Select keep their size, so their row is as wide as it is.
    const wide = g.boxes.every((b) => b.c.kind === 'meta') ? g.w : g.w * k
    const top = bottom - g.h * k, start = clamp(column, edge + wide / 2, r.w - edge - wide / 2) - wide / 2
    for (const b of g.boxes) out[b.c.key] = { ...usual[b.c.key], x: clamp((start + b.x * (b.c.kind === 'meta' ? 1 : k)) / r.w, 0, 1), y: clamp((top + b.y * k) / r.h, 0, 1), size: clamp(usual[b.c.key].size * k, 0.05, 0.6) }
    bottom = top - gap * k
  }
  return out
}
