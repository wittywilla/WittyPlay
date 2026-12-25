// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Ready layouts for a console's controller: the ways people most often want its buttons, one press each. They are
// worked out from what the console's controller has, so a console added later gets them too. No browser in here.
import type { Binding, PadMap } from './mapping'
import type { PadFamily } from './words'

export type Ready = { id: string; name: string; about: string; map: PadMap } // map: only what differs from the standard

type Target = { id: number; label: string; group: string }

const button = (b: Binding | null | undefined) => (b && 'b' in b ? b.b : null)
// The letter printed on each face button, by where it is, for the controllers that print letters as an Xbox pad does.
const LETTERS: Record<string, number> = { A: 0, B: 1, X: 2, Y: 3 }

export function readyLayouts(console: string, targets: Target[], defaults: PadMap, family: PadFamily): Ready[] {
  const out: Ready[] = [{ id: 'standard', name: `${console} standard`, about: 'Each button where it was on the console', map: {} }]
  const face = targets.filter((t) => t.group === 'face')
  // The console's two main buttons: the ones on the bottom and right of its controller.
  const at = (b: number) => face.find((t) => button(defaults[t.id]) === b)
  const bottom = at(0), right = at(1), left = at(2)
  const add = (id: string, name: string, about: string, map: PadMap) => {
    const changes = Object.entries(map).some(([k, v]) => button(v) !== button(defaults[Number(k)]))
    const same = out.some((r) => Object.keys({ ...r.map, ...map }).every((k) => button(r.map[Number(k)] ?? defaults[Number(k)]) === button(map[Number(k)] ?? defaults[Number(k)])))
    if (changes && !same) out.push({ id, name, about, map })
  }
  const lettered = face.filter((t) => t.label in LETTERS)
  if ((family === 'xbox' || family === 'generic') && lettered.length >= 2) {
    add('letters', 'Match the letters', 'The game’s A is your controller’s A, and so on', Object.fromEntries(lettered.map((t) => [t.id, { b: LETTERS[t.label] }])))
  }
  if (bottom && right) add('swap', 'Swap the two main buttons', `${bottom.label} and ${right.label} trade places`, { [bottom.id]: { b: 1 }, [right.id]: { b: 0 } })
  if (face.length === 2 && bottom && right && !left) add('thumb', 'Bottom and left', 'Both under the thumb’s easiest reach', { [right.id]: { b: 0 }, [bottom.id]: { b: 2 } })
  const l = targets.find((t) => button(defaults[t.id]) === 4), r = targets.find((t) => button(defaults[t.id]) === 5)
  if (l && r && !targets.some((t) => button(defaults[t.id]) === 6 || button(defaults[t.id]) === 7)) add('triggers', 'Shoulders on the triggers', `${l.label} and ${r.label} move to the triggers`, { [l.id]: { b: 6 }, [r.id]: { b: 7 } })
  return out
}

/** Which ready layout the buttons are in now, if any. */
export function readyNow(list: Ready[], targets: Target[], defaults: PadMap, map: PadMap): string | null {
  const same = (a: Binding | null | undefined, b: Binding | null | undefined) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null)
  return list.find((r) => targets.every((t) => same(map[t.id], r.map[t.id] ?? defaults[t.id])))?.id ?? null
}
