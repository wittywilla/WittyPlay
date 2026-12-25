// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// Save states' names, the rules with no browser in them. The server keeps a save's name in the note beside it
// (stream.SlotMeta), so it follows the person to every device; these are the same rules the apps follow.

/** A save state as the server lists it (GET /games/{id}/saves): name is there when the person gave it one. */
export type SaveSlot = { slot: number; updatedAt: number; size: number; hasThumb: boolean; core?: string; name?: string; kind?: 'battery' }

/** The longest name a save may have, in characters, as the server allows (stream.MaxSlotNameRunes). */
export const MAX_SAVE_NAME = 80

/** A name as the server keeps it: line breaks, tabs and runs of spaces become one space, the ends trimmed. */
export const cleanSaveName = (name: string): string => name.replace(/[\s\p{Cc}]+/gu, ' ').trim()

/** Whether a name fits, counted in characters (an é or a 😀 is one), as the server counts them. */
export const saveNameFits = (name: string): boolean => [...cleanSaveName(name)].length <= MAX_SAVE_NAME

/** The name a new save starts with: the date and time now, in the person's own way of writing them. */
export const defaultSaveName = (now: Date = new Date(), locale?: string): string =>
  new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(now)

type Slots = { undoSlot?: number; prevAutoSlot?: number } | null | undefined

/** The save states of a list: the earlier in-game saves listed with them can't be loaded into a running game. */
export const statesOf = <T extends { kind?: string }>(list: T[]): T[] => list.filter((s) => !s.kind)

/** A slot by its number, for a save with no name: "Slot 3", or what the kept ones are. */
export const slotName = (n: number, schema?: Slots): string =>
  n === 0 ? 'Automatic' : n === (schema?.undoSlot ?? 100) ? 'Before the last load' : n >= (schema?.prevAutoSlot ?? 101) && n < 200 ? 'Before starting over' : n >= 200 ? 'Earlier in-game save' : `Slot ${n}`

/** What a save is called wherever saves are listed: the name it was given, else its slot. */
export const saveTitle = (s: { slot: number; name?: string }, schema?: Slots): string => (s.name ? s.name : slotName(s.slot, schema))

/** The address that stops a game: Save and quit writes the resume state, Quit without saving doesn't. */
export const stopPath = (sessionId: string, save: boolean): string =>
  `/modules/wittyplay/play/${encodeURIComponent(sessionId)}${save ? '' : '?save=false'}`

/** What Save asks before writing over a save, naming the one that goes. */
export const replaceQuestion = (s: { slot: number; name?: string }, schema?: Slots): string => `Replace “${saveTitle(s, schema)}”?`
