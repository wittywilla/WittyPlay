// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useUserPref } from './app/host/ui/userPrefs'
import { colours } from './app/world/art'
import { DOWN, LEFT, RIGHT, UP, type Control, type ControlsData, type Layout, type Orientation, type SavedLayout, type Shape, type Spot } from './consoles'
import { clamp, isStick, layoutFor, orientationOf, placed, shapeFor, onStick as fingerOnStick, touchMask, touchStick, unitOf, boxOf, oneHanded, shownOpacity, type Hand } from './touch'

// The on-screen controller, and the editor that rearranges it. Fingers are tracked
// on the whole area rather than on each button, so sliding from one button to the
// next works as it does on a real pad.

export function useOrientation(): Orientation {
  const get = (): Orientation => (window.matchMedia?.('(orientation: portrait)').matches ? 'portrait' : 'landscape')
  const [o, setO] = useState<Orientation>(get)
  useEffect(() => {
    const on = () => setO(get())
    window.addEventListener('resize', on)
    window.addEventListener('orientationchange', on)
    return () => { window.removeEventListener('resize', on); window.removeEventListener('orientationchange', on) }
  }, [])
  return o
}

/** The shape of screen this is now, which a layout is kept for. */
export function useShape(tv: boolean): Shape {
  const get = () => shapeFor(window.innerWidth, window.innerHeight, window.matchMedia?.('(pointer: coarse)').matches ?? false, tv)
  const [shape, setShape] = useState<Shape>(get)
  useEffect(() => {
    const on = () => setShape(get())
    on()
    window.addEventListener('resize', on)
    window.addEventListener('orientationchange', on)
    return () => { window.removeEventListener('resize', on); window.removeEventListener('orientationchange', on) }
  }, [tv])
  return shape
}

function useSize(ref: React.RefObject<HTMLElement | null>) {
  const [size, setSize] = useState({ w: 0, h: 0 })
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const read = () => setSize({ w: el.clientWidth, h: el.clientHeight })
    read()
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(read) : null
    ro?.observe(el)
    window.addEventListener('resize', read)
    return () => { ro?.disconnect(); window.removeEventListener('resize', read) }
  }, [ref])
  return size
}

// The shapes some consoles print on their buttons, drawn rather than typed: a character's
// size and position change from one phone's font to the next, and these sit dead centre.
const SHAPES: Record<string, React.ReactNode> = {
  '□': <rect x="33" y="33" width="34" height="34" rx="2" />,
  '△': <path d="M50 28l23 40H27z" />,
  '○': <circle cx="50" cy="50" r="21" />,
  '✕': <path d="M32 32l36 36M68 32L32 68" />,
}

// A stick's directions on separate buttons, as on a three-handled pad.
const ARROW: Record<string, string> = { up: 'M50 26l24 42H26z', down: 'M50 74L26 32h48z', left: 'M26 50l42-24v48z', right: 'M74 50L32 74V26z' }

function ButtonFace({ c, active }: { c: Control; active: boolean }) {
  const direction = /^C (up|down|left|right)$/.exec(c.label)?.[1]
  const shape = SHAPES[c.label]
  if (direction) {
    return <span className={'wp-face wp-face-' + c.kind + (active ? ' on' : '')}><svg viewBox="0 0 100 100" aria-hidden="true" className="wp-arrow"><path d={ARROW[direction]} /></svg></span>
  }
  const long = c.label.length > 2
  return (
    <span className={'wp-face wp-face-' + c.kind + (active ? ' on' : '') + (long ? ' long' : '')}>
      {shape ? <svg viewBox="0 0 100 100" aria-hidden="true" className="wp-shape">{shape}</svg> : <span className="wp-face-label">{c.label}</span>}
    </span>
  )
}

function ControlFace({ c, active, mask, knob }: { c: Control; active: boolean; mask?: number; knob?: { x: number; y: number } }) {
  if (isStick(c)) {
    return (
      <svg viewBox="0 0 100 100" aria-hidden="true" className="wp-stick">
        <circle className="wp-stick-well" cx="50" cy="50" r="47" />
        <circle className="wp-stick-ring" cx="50" cy="50" r="30" />
        <g style={{ transform: `translate(${(knob?.x || 0) * 26}px, ${(knob?.y || 0) * 26}px)` }}>
          <circle className="wp-stick-cap" cx="50" cy="50" r="24" />
          <circle className="wp-stick-dimple" cx="50" cy="50" r="14" />
        </g>
      </svg>
    )
  }
  if (c.kind === 'dpad') {
    const on = (bit: number) => (mask !== undefined && (mask & (1 << bit)) ? ' on' : '')
    return (
      <svg viewBox="0 0 100 100" aria-hidden="true" className="wp-dpad">
        <path className="wp-dpad-shape" d="M37 3h26a5 5 0 015 5v24h24a5 5 0 015 5v26a5 5 0 01-5 5H68v24a5 5 0 01-5 5H37a5 5 0 01-5-5V68H8a5 5 0 01-5-5V37a5 5 0 015-5h24V8a5 5 0 015-5z" />
        <circle className="wp-dpad-hub" cx="50" cy="50" r="9" />
        <path className={'wp-dpad-arrow' + on(UP)} d="M50 11l9 11H41z" />
        <path className={'wp-dpad-arrow' + on(DOWN)} d="M50 89l-9-11h18z" />
        <path className={'wp-dpad-arrow' + on(LEFT)} d="M11 50l11-9v18z" />
        <path className={'wp-dpad-arrow' + on(RIGHT)} d="M89 50l-11 9V41z" />
      </svg>
    )
  }
  return <ButtonFace c={c} active={active} />
}

// On a console with a touch screen, a finger that isn't on a button is the stylus.
export type OnPoint = (clientX: number, clientY: number, phase: 'down' | 'move' | 'up') => void

export function TouchControls({ data, shape, onMask, onStick, onPoint }: { data: ControlsData; shape: Shape; onMask: (mask: number) => void; onStick: (x: number, y: number) => void; onPoint?: OnPoint }) {
  const area = useRef<HTMLDivElement>(null)
  const size = useSize(area)
  const controls = data.controls
  const layout = useMemo(() => layoutFor(data, shape), [data, shape])
  const points = useRef(new Map<number, { x: number; y: number }>())
  const lastMask = useRef(0)
  const [mask, setMask] = useState(0)
  const stylus = useRef<number | null>(null)
  const hasStick = useMemo(() => controls.some((c) => isStick(c) && !layout[c.key]?.hidden), [controls, layout])
  const [knob, setKnob] = useState({ x: 0, y: 0 })
  const stickFinger = useRef<number | null>(null)
  const [tick] = useUserPref('touchTick', 1)

  const update = useCallback(() => {
    const el = area.current
    if (!el) return
    const rect = { w: el.clientWidth, h: el.clientHeight }
    const others = [...points.current].filter(([id]) => id !== stickFinger.current).map(([, p]) => p)
    const m = touchMask(others, controls, layout, rect)
    if (hasStick) {
      const held = stickFinger.current !== null ? points.current.get(stickFinger.current) ?? null : null
      const s = touchStick(held, controls, layout, rect)
      setKnob(s)
      onStick(s.x, s.y)
    }
    if (m !== lastMask.current) {
      if (tick && m & ~lastMask.current) navigator.vibrate?.(12) // a press, not a release
      lastMask.current = m
      setMask(m)
      onMask(m)
    }
  }, [controls, layout, onMask, onStick, hasStick, tick])
  const tall = orientationOf(shape) === 'portrait'
  const usual = data.defaults.touch[orientationOf(shape)]

  useEffect(() => () => { onMask(0); onStick(0, 0) }, [onMask, onStick])

  const track = (e: React.PointerEvent) => {
    if (e.pointerType === 'mouse' && e.buttons === 0) return
    const r = area.current!.getBoundingClientRect()
    const pt = { x: e.clientX - r.left, y: e.clientY - r.top }
    if (stylus.current === e.pointerId) { onPoint?.(e.clientX, e.clientY, 'move'); return }
    const onStickNow = !points.current.has(e.pointerId) && stickFinger.current === null && hasStick && fingerOnStick(pt, controls, layout, { w: r.width, h: r.height })
    if (onPoint && !onStickNow && e.type === 'pointerdown' && stylus.current === null && touchMask([pt], controls, layout, { w: r.width, h: r.height }) === 0) {
      stylus.current = e.pointerId
      onPoint(e.clientX, e.clientY, 'down')
      return
    }
    if (onStickNow) stickFinger.current = e.pointerId
    points.current.set(e.pointerId, pt)
    update()
  }
  const release = (e: React.PointerEvent) => {
    if (stylus.current === e.pointerId) {
      stylus.current = null
      onPoint?.(e.clientX, e.clientY, 'up')
      return
    }
    points.current.delete(e.pointerId)
    if (stickFinger.current === e.pointerId) stickFinger.current = null
    update()
  }
  const unit = unitOf(size)
  return (
    <div ref={area} className={'wp-touch wp-pad-' + (data.pad?.art || 'dual') + (tall ? ' tall' : '')} style={colours(data.console)} aria-hidden="true" onPointerDown={(e) => { e.preventDefault(); try { (e.target as Element).setPointerCapture?.(e.pointerId) } catch { /* fine */ } track(e) }} onPointerMove={(e) => { if (points.current.has(e.pointerId) || stylus.current === e.pointerId) track(e) }}
      onPointerUp={release} onPointerCancel={release} onLostPointerCapture={release} onContextMenu={(e) => e.preventDefault()}>
      {size.w > 0 && controls.map((c) => {
        const p = layout[c.key]
        if (!p || p.hidden) return null
        const px = p.size * unit, box = boxOf(c, p.size, unit)
        return (
          <div key={c.key} className={'wp-ctl wp-ctl-' + c.kind} style={{ left: p.x * size.w - box.w / 2, top: p.y * size.h - box.h / 2, width: box.w, height: box.h, opacity: shownOpacity(p.opacity, usual[c.key]?.opacity, tall), fontSize: c.kind === 'meta' ? Math.max(px * 0.26, 16) : c.kind === 'shoulder' ? Math.max(px * 0.38, 18) : px * 0.38 }}>
            <ControlFace c={c} active={c.kind !== 'dpad' && c.kind !== 'stick' && !!(mask & (1 << c.id))} mask={c.kind === 'dpad' ? mask : undefined} knob={isStick(c) ? knob : undefined} />
          </div>
        )
      })}
    </div>
  )
}

// The editor: drag anything, or choose it from the list to change it with sliders
// and keys. Everything here works without a touch screen: with arrow keys or a D-pad,
// OK picks a control up, the arrows move it, and OK puts it down.
export function TouchEditor({ data, shape, onSave, onClose }: { data: ControlsData; shape: Shape; onSave: (l: SavedLayout | null) => Promise<void>; onClose: () => void }) {
  const orientation = orientationOf(shape)
  const [tick, setTick] = useUserPref('touchTick', 1)
  const saved = data.saved.layouts[shape]
  const area = useRef<HTMLDivElement>(null)
  const size = useSize(area)
  const controls = data.controls
  const [layout, setLayout] = useState<Layout>(() => layoutFor(data, shape))
  // The menu button and the shortcuts bar stay where the player puts them unless they are moved.
  const [spots, setSpots] = useState<{ menu?: Spot; touchbar?: Spot }>(() => ({ menu: saved?.menu, touchbar: saved?.touchbar }))
  const [together, setTogether] = useState(!!saved?.faceTogether)
  const [sel, setSel] = useState<string>(controls[0]?.key || '')
  const [grabbed, setGrabbed] = useState(false)
  const [note, setNote] = useState('')
  const [saving, setSaving] = useState(false)
  // On a phone the options would squash the picture of the layout, so they wait behind their button.
  const [tucked, setTucked] = useState(() => Math.min(window.innerWidth, window.innerHeight) < 600) // the panel out of the way, to see all of the layout
  const drag = useRef<{ id: number; key: string; dx: number; dy: number } | null>(null)
  const scaleFrom = useRef<Layout | null>(null)
  useEffect(() => {
    setLayout(layoutFor(data, shape))
    setSpots({ menu: data.saved.layouts[shape]?.menu, touchbar: data.saved.layouts[shape]?.touchbar })
  }, [data, shape])

  const change = (k: string, patch: Partial<Layout[string]>) => setLayout((l) => ({ ...l, [k]: { ...l[k], ...patch } }))
  const name = (k: string) => controls.find((c) => c.key === k)?.label || k
  const finish = async () => {
    setSaving(true)
    // What an app keeps in the same layout, such as where two screens are, stays as it is.
    try { await onSave({ ...saved, controls: layout, ...spots, faceTogether: together }); onClose() } catch (e: any) { setNote(e?.message || 'That couldn’t be saved'); setSaving(false) }
  }
  const reset = () => { setLayout(data.defaults.touch[orientation]); setSpots({}); setNote('Back to the default layout') }
  const hands = (h: Hand | 'both') => {
    const usual = data.defaults.touch[orientation]
    // Measured on the screen the game is played on, not the smaller canvas beside the options.
    setLayout(h === 'both' ? usual : oneHanded(usual, controls, { w: window.innerWidth, h: window.innerHeight }, h))
    setNote(h === 'both' ? 'Set out for two hands' : `Set out for the ${h} thumb. Save keeps it.`)
    setTucked(true) // shown as it will be, on the whole screen
  }
  // Where a control goes, and with "together" on, every face button by as much.
  const move = (key: string, x: number, y: number) => {
    const faces = new Set(controls.filter((c) => c.kind === 'face').map((c) => c.key))
    setLayout((l) => {
      const from = l[key]
      if (!together || !faces.has(key)) return { ...l, [key]: { ...from, x: clamp(x, 0, 1), y: clamp(y, 0, 1) } }
      const dx = x - from.x, dy = y - from.y
      return Object.fromEntries(Object.entries(l).map(([k, p]) => [k, faces.has(k) ? { ...p, x: clamp(p.x + dx, 0, 1), y: clamp(p.y + dy, 0, 1) } : p]))
    })
  }
  const bars = [['menu', 'Menu button', { x: 0.98, y: 0.02 }], ['touchbar', 'Shortcuts bar', { x: 0.7, y: orientation === 'portrait' ? 0.16 : 0.02 }]] as const
  const moveSpot = (k: 'menu' | 'touchbar', x: number, y: number) => setSpots((s) => ({ ...s, [k]: { x: clamp(x, 0, 1), y: clamp(y, 0, 1) } }))
  const unit = unitOf(size)
  const selP = layout[sel]

  const startDrag = (e: React.PointerEvent, key: string) => {
    e.preventDefault()
    e.stopPropagation()
    setSel(key)
    const r = area.current!.getBoundingClientRect()
    const p = layout[key]
    drag.current = { id: e.pointerId, key, dx: e.clientX - r.left - p.x * r.width, dy: e.clientY - r.top - p.y * r.height }
    try { (e.currentTarget as Element).setPointerCapture?.(e.pointerId) } catch { /* fine */ }
  }
  const moveDrag = (e: React.PointerEvent) => {
    const d = drag.current
    if (!d || d.id !== e.pointerId) return
    const r = area.current!.getBoundingClientRect()
    if (d.key === 'menu' || d.key === 'touchbar') moveSpot(d.key, (e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height)
    else move(d.key, (e.clientX - r.left - d.dx) / r.width, (e.clientY - r.top - d.dy) / r.height)
  }
  const nudgeSpot = (e: React.KeyboardEvent, k: 'menu' | 'touchbar', at: Spot) => {
    const by: Record<string, [number, number]> = { ArrowLeft: [-0.02, 0], ArrowRight: [0.02, 0], ArrowUp: [0, -0.02], ArrowDown: [0, 0.02] }
    if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); setGrabbed((g) => !g); return }
    const m = grabbed && by[e.key]
    if (!m) return
    e.preventDefault()
    moveSpot(k, at.x + m[0], at.y + m[1])
  }
  const nudge = (e: React.KeyboardEvent) => {
    if (e.key === 'Enter' || e.key === ' ') { // pick up, or put down
      e.preventDefault()
      setGrabbed((g) => { setNote(g ? `${name(sel)} put down` : `${name(sel)} picked up: use the arrows to move it`); return !g })
      return
    }
    if (!grabbed) return // the arrows move between controls, as everywhere else
    const step = e.shiftKey ? 0.05 : 0.01
    const steps: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }
    const m = steps[e.key]
    if (!m || !selP) return
    e.preventDefault()
    move(sel, selP.x + m[0], selP.y + m[1])
  }

  return (
    <div className={'wp-editor' + (tucked ? ' tucked' : '') + ' wp-pad-' + (data.pad?.art || 'dual')} role="dialog" aria-label={`Touch controls for ${orientation} screens`}>
      {/* With the options out of the way, the way out stays: Cancel, as Esc and Back do. */}
      <div className="wp-editor-corner">
        <button type="button" className="wp-btn wp-editor-tuck" onClick={() => setTucked((t) => !t)} aria-expanded={!tucked}>{tucked ? 'Options' : 'Hide options'}</button>
        {tucked && <button type="button" className="wp-btn" onClick={onClose}>Cancel</button>}
        {tucked && <button type="button" className="wp-btn primary" disabled={saving} aria-busy={saving} onClick={finish}>{saving ? 'Saving…' : 'Save'}</button>}
      </div>
      <div ref={area} className="wp-editor-area" onPointerMove={moveDrag} onPointerUp={() => { drag.current = null }} onPointerCancel={() => { drag.current = null }}>
        {size.w > 0 && controls.map((c) => {
          const p = layout[c.key]
          if (!p) return null
          const px = p.size * unit, box = boxOf(c, p.size, unit)
          return (
            <button key={c.key} type="button" className={'wp-ctl wp-ctl-' + c.kind + ' wp-ctl-edit' + (sel === c.key ? ' selected' : '') + (p.hidden ? ' hidden' : '')}
              style={{ left: p.x * size.w - box.w / 2, top: p.y * size.h - box.h / 2, width: box.w, height: box.h, opacity: p.hidden ? 0.25 : shownOpacity(p.opacity, data.defaults.touch[orientation][c.key]?.opacity, orientation === 'portrait'), fontSize: c.kind === 'meta' ? Math.max(px * 0.26, 13) : px * 0.38 }}
              aria-label={`${c.label}: press to pick up, then move with the arrow keys`} aria-pressed={sel === c.key && grabbed}
              onPointerDown={(e) => startDrag(e, c.key)} onFocus={() => { setSel(c.key); setGrabbed(false) }} onKeyDown={nudge}>
              <ControlFace c={c} active={false} />
            </button>
          )
        })}
        {bars.map(([k, label, usual]) => {
          const at = spots[k] || usual
          return (
            <button key={k} type="button" className={'wp-btn wp-editor-spot' + (sel === k ? ' selected' : '')} style={placed(at)}
              aria-label={`${label}: press to pick up, then move with the arrow keys`} aria-pressed={sel === k && grabbed}
              onPointerDown={(e) => { e.preventDefault(); e.stopPropagation(); setSel(k); drag.current = { id: e.pointerId, key: k, dx: 0, dy: 0 }; try { e.currentTarget.setPointerCapture?.(e.pointerId) } catch { /* fine */ } }}
              onFocus={() => { setSel(k); setGrabbed(false) }} onKeyDown={(e) => nudgeSpot(e, k, at)}>{label}</button>
          )
        })}
      </div>
      <div className="wp-editor-panel">
        <h2>Touch controls <span className="wp-muted">· {orientation}</span></h2>
        <p className="wp-muted">Saved for screens of this shape and this console. Drag a control, or press it and use the arrow keys.</p>
        <div className="wp-editor-hands" role="group" aria-label="Set out for">
          <button type="button" className="wp-btn" onClick={() => hands('left')}>Left hand only</button>
          <button type="button" className="wp-btn" onClick={() => hands('both')}>Both hands</button>
          <button type="button" className="wp-btn" onClick={() => hands('right')}>Right hand only</button>
        </div>
        <label><input type="checkbox" checked={together} onChange={(e) => setTogether(e.target.checked)} /> Face buttons together</label>
        {selP && (
          <div className="wp-editor-sel">
            <b>{name(sel)}</b>
            <label>Size<input type="range" min={0.05} max={0.6} step={0.005} value={selP.size} onChange={(e) => change(sel, { size: Number(e.target.value) })} /></label>
            <label>Opacity<input type="range" min={0.1} max={1} step={0.05} value={selP.opacity} onChange={(e) => change(sel, { opacity: Number(e.target.value) })} /></label>
          </div>
        )}
        <fieldset className="wp-editor-list">
          <legend>Show</legend>
          {controls.map((c) => (
            <label key={c.key} className={sel === c.key ? 'on' : ''}>
              <input type="checkbox" checked={!layout[c.key]?.hidden} onChange={(e) => { change(c.key, { hidden: !e.target.checked }); setSel(c.key) }} /> {c.label}
            </label>
          ))}
        </fieldset>
        {'vibrate' in navigator && <label className="wp-editor-all wp-editor-tick"><input type="checkbox" checked={!!tick} onChange={(e) => void setTick(e.target.checked ? 1 : 0)} /> Vibrate when a button is pressed</label>}
        <label className="wp-editor-all">All controls’ size
          <input type="range" min={0.6} max={1.5} step={0.05} defaultValue={1} onPointerDown={() => { scaleFrom.current = layout }} onFocus={() => { scaleFrom.current = layout }} onChange={(e) => {
            const v = Number(e.target.value)
            const from = scaleFrom.current || layout
            setLayout(Object.fromEntries(Object.entries(from).map(([k, p]) => [k, { ...p, size: clamp(p.size * v, 0.05, 0.6) }])))
          }} />
        </label>
        <label className="wp-editor-all">All controls’ opacity
          <input type="range" min={0.1} max={1} step={0.05} defaultValue={selP?.opacity ?? 0.7} onChange={(e) => {
            const v = Number(e.target.value)
            setLayout((l) => Object.fromEntries(Object.entries(l).map(([k, p]) => [k, { ...p, opacity: v }])))
          }} />
        </label>
        <div className="wp-row" aria-live="polite">{note}</div>
        <div className="wp-row wp-editor-actions">
          <button type="button" className="wp-btn" onClick={reset}>Reset</button>
          <span className="wp-grow" />
          <button type="button" className="wp-btn" onClick={onClose}>Cancel</button>
          <button type="button" className="wp-btn primary" disabled={saving} aria-busy={saving} onClick={finish}>{saving ? 'Saving…' : 'Save'}</button>
        </div>
      </div>
    </div>
  )
}
