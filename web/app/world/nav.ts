// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Moving about without a mouse: arrow keys, a remote and controllers move the focus to what is next in that direction,
// OK presses it, and Back is one level up. While a game is played its keys and buttons are the game's; its menus are
// moved about in the same way. A controller is only looked at while one is connected, so an idle page does nothing.
import { useEffect } from 'react'
import { nearest, isBackKey } from '../host/ui/spatial'
import { familyOf } from '../../words'
import { lookNow, still } from './look'
import { blip } from './sounds'

const CAN = 'button:not([disabled]), a[href], input:not([disabled]):not([type=hidden]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex="0"]'
type Way = 'ArrowLeft' | 'ArrowRight' | 'ArrowUp' | 'ArrowDown'

const shown = (e: Element) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden' && !e.closest('[inert], [aria-hidden=true]') }

/** What the focus moves within: the last thing open over the page, or the page; null while a game has the keys. */
export function layer(): HTMLElement | null {
  const open = [...document.querySelectorAll<HTMLElement>('[role=dialog], [role=alertdialog], [role=menu], .wps, .wp-editor')].filter(shown)
  if (open.length) return open[open.length - 1]
  if (document.querySelector('.wp-root')) return document.querySelector<HTMLElement>('.wp-root .wp-load')
  return document.querySelector<HTMLElement>('.world')
}

const list = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>(CAN)].filter((e) => e.tabIndex >= 0 && shown(e))

/** What is next from a box in a direction: along a row only what stands in that row; up and down the nearest line first. */
export function next<T>(from: DOMRect, way: Way, all: { it: T; r: DOMRect }[]): T | undefined {
  const across = way === 'ArrowLeft' || way === 'ArrowRight'
  let best: T | undefined, least = Infinity
  for (const { it, r } of all) {
    const ahead = way === 'ArrowRight' ? r.left - from.right : way === 'ArrowLeft' ? from.left - r.right : way === 'ArrowDown' ? r.top - from.bottom : from.top - r.bottom
    const past = way === 'ArrowRight' ? r.left > from.left + 1 && r.right > from.right : way === 'ArrowLeft' ? r.right < from.right - 1 && r.left < from.left : way === 'ArrowDown' ? r.top > from.top + 1 && r.bottom > from.bottom : r.bottom < from.bottom - 1 && r.top < from.top
    if (!past || ahead < -Math.min(across ? r.width : r.height, across ? from.width : from.height) / 2) continue
    const overlap = across ? Math.min(r.bottom, from.bottom) - Math.max(r.top, from.top) : Math.min(r.right, from.right) - Math.max(r.left, from.left)
    if (across && overlap <= Math.min(r.height, from.height) * 0.2) continue
    const aside = overlap > 0 ? 0 : -overlap
    const middle = across ? Math.abs((r.top + r.bottom) / 2 - (from.top + from.bottom) / 2) : Math.abs((r.left + r.right) / 2 - (from.left + from.right) / 2)
    const score = Math.max(0, ahead) * (across ? 1 : 3) + aside * 1.5 + middle * (across ? 1 : 0.35)
    if (score < least) { least = score; best = it }
  }
  return best
}

let quick = false
export function focusOn(e: HTMLElement | null | undefined, smooth = !quick && !still()) {
  if (!e) return
  e.focus({ preventScroll: true })
  // A view inside another window (the app's) can hold the keys without counting as focused, and then no focus style shows.
  document.querySelector('.w-nav')?.classList.remove('w-nav')
  if (!document.hasFocus()) e.classList.add('w-nav')
  const row = e.closest<HTMLElement>('[data-scrolls]')
  const behavior: ScrollBehavior = smooth ? 'smooth' : 'instant'
  if (row) { const a = row.getBoundingClientRect(), b = e.getBoundingClientRect(); row.scrollBy({ left: (b.left + b.right) / 2 - (a.left + a.right) / 2, behavior }) }
  const page = e.closest<HTMLElement>('.w-page')
  if (page) {
    const a = page.getBoundingClientRect(), b = (e.closest<HTMLElement>('[data-block]') ?? e).getBoundingClientRect()
    const top = a.top + a.height * 0.05, foot = a.bottom - a.height * 0.03
    // What fits with the page at its beginning is shown with its heading.
    if (page.scrollTop > 0 && b.bottom + page.scrollTop <= foot) page.scrollTo({ top: 0, behavior })
    else if (b.height > foot - top) { const c = e.getBoundingClientRect(); if (c.top < top) page.scrollBy({ top: c.top - top, behavior }); else if (c.bottom > foot) page.scrollBy({ top: c.bottom - foot, behavior }) }
    else if (b.top < top) page.scrollBy({ top: b.top - top, behavior })
    else if (b.bottom > foot) page.scrollBy({ top: b.bottom - foot, behavior })
  } else e.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior })
}

export function firstFocus(root: HTMLElement | null = layer()) {
  if (!root) return
  const all = list(root)
  focusOn(root.querySelector<HTMLElement>('[data-first]') ?? all.find((e) => !e.closest('.w-top, .w-dock, .w-crumb')) ?? all[0], false)
}

let lost: DOMRect | null = null
function move(way: Way): boolean {
  const root = layer()
  if (!root) return false
  const here = document.activeElement as HTMLElement | null
  const all = list(root)
  if (!here || !all.includes(here)) {
    if (lost && all.length) focusOn(nearest(lost, all, (e) => e.getBoundingClientRect())); else firstFocus(root)
    return true
  }
  // The page comes first: the dock floats over it, and is only reached from the page's last line.
  const from = here.getBoundingClientRect(), page = here.closest('.w-page')
  const find = (of: HTMLElement[]) => next(from, way, of.filter((e) => e !== here).map((it) => ({ it, r: it.getBoundingClientRect() })))
  const to = (page && find(all.filter((e) => page.contains(e)))) ?? find(all)
  if (!to) return false
  focusOn(to)
  lost = to.getBoundingClientRect()
  if (lookNow().sounds) blip('move')
  return true
}

const typing = (e: Element | null) => !!e?.matches('input:not([type=range]):not([type=checkbox]):not([type=radio]):not([type=color]), textarea, select')

const key = (name: string) => {
  const at = (document.activeElement && document.activeElement !== document.body ? document.activeElement : layer()) ?? document.body
  const e = new KeyboardEvent('keydown', { key: name, code: name, bubbles: true, cancelable: true })
  at.dispatchEvent(e)
  return e.defaultPrevented
}

export type Pressed = 'west' | 'north' | 'lb' | 'rb' | 'start'

/** One listener for the whole world. `back` is one level up; `pressed` is a controller's other buttons. */
export function useNav(back: () => void, pressed: (b: Pressed) => void) {
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return
      if (e.key.startsWith('Arrow')) {
        const here = document.activeElement
        if (typing(here) && (e.key === 'ArrowLeft' || e.key === 'ArrowRight' || here!.tagName === 'SELECT' && e.isTrusted)) return
        if (here?.matches('input[type=range]') && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) return
        if (!layer()) return
        quick = e.repeat
        if (move(e.key as Way)) e.preventDefault()
        return
      }
      if (document.querySelector('.wp-root')) return
      if (e.key === 'Escape' || isBackKey(e) || (e.key === 'Backspace' && !typing(document.activeElement))) { e.preventDefault(); back() }
      else if (e.key === '/' && !typing(document.activeElement)) { e.preventDefault(); pressed('north') }
      else if (e.key === 'PageUp' || e.key === 'PageDown') { if (!e.isTrusted || document.documentElement.classList.contains('tv-mode')) { e.preventDefault(); pressed(e.key === 'PageUp' ? 'lb' : 'rb') } }
    }
    window.addEventListener('keydown', down)

    // Controllers. Every button has to be let go once after what is on the screen changed hands (a game's menu opened),
    // so a press that opened something doesn't also press the first thing in it.
    let frame = 0, armed = false, was: HTMLElement | null = null
    const held = new Map<string, number>()
    const pads = () => { try { return [...navigator.getGamepads()].filter((p): p is Gamepad => !!p?.connected) } catch { return [] } }
    const step = (now: number) => {
      const all = pads()
      if (!all.length) { frame = 0; return }
      frame = requestAnimationFrame(step)
      if (document.hidden) return
      const root = layer()
      if (root !== was) { if (!root || !was || !was.isConnected) armed = false; was = root }
      if (!root || document.querySelector('.listening, .wps-listen')) { armed = false; return }
      const on = new Set<string>()
      for (const p of all) {
        const b = (n: number) => !!p.buttons[n]?.pressed
        const swap = familyOf(p.id) === 'nintendo'
        if (b(swap ? 1 : 0)) on.add('ok'); if (b(swap ? 0 : 1)) on.add('back')
        if (b(swap ? 3 : 2)) on.add('west'); if (b(swap ? 2 : 3)) on.add('north')
        if (b(4)) on.add('lb'); if (b(5)) on.add('rb'); if (b(9)) on.add('start')
        const [x = 0, y = 0] = p.axes
        if (b(12) || y < -0.55) on.add('ArrowUp'); if (b(13) || y > 0.55) on.add('ArrowDown')
        if (b(14) || x < -0.55) on.add('ArrowLeft'); if (b(15) || x > 0.55) on.add('ArrowRight')
      }
      if (!armed) { if (!on.size) armed = true; held.clear(); return }
      for (const k of [...held.keys()]) if (!on.has(k)) held.delete(k)
      for (const k of on) {
        const at = held.get(k)
        const arrow = k.startsWith('Arrow')
        if (at !== undefined && (!arrow || now < at)) continue
        held.set(k, now + (at === undefined ? 380 : 105))
        if (arrow) { quick = at !== undefined; key(k) }
        else if (k === 'back') key('Escape')
        else if (k === 'ok') {
          const el = document.activeElement as HTMLElement | null
          key('F24') // tells the prompts that a controller is in hand
          if (el && root.contains(el) && el !== document.body) el.click(); else firstFocus(root)
        } else if (!document.querySelector('.wp-root')) { key('F24'); pressed(k as Pressed) }
      }
    }
    const look = () => { if (!frame && pads().length) frame = requestAnimationFrame(step) }
    window.addEventListener('gamepadconnected', look)
    look()
    return () => { window.removeEventListener('keydown', down); window.removeEventListener('gamepadconnected', look); cancelAnimationFrame(frame) }
  }, [back, pressed])
}
