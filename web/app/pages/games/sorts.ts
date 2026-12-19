// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// The orders a games library can be put in (the sorts of listGames). The first ones are chips on the page, which
// the Select button cycles through; the others are chosen in the Filter and sort sheet, and the chip of the one
// chosen shows meanwhile.
export const SORTS = [
  { id: 'rating', label: 'Highest rated' },
  { id: 'newest', label: 'Newest first' },
  { id: 'oldest', label: 'Oldest first' },
  { id: 'title', label: 'A to Z' },
] as const
export const MORE_SORTS = [
  { id: 'added', label: 'Recently added' },
  { id: 'played', label: 'Most played' },
  { id: 'favourites', label: 'Favourites' },
] as const
export const DEFAULT_SORT = 'rating'
