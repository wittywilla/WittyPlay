// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// The orders a games library can be put in (the sort and desc of listGames). The first ones are chips on the page,
// which the Select button cycles through; the others are chosen in the Filter and sort sheet, and the chip of the one
// chosen shows meanwhile. A sort with a direction has two options, one for each way round, both sending the same
// sort: the route's default way (desc empty) and the other (desc=0 for the sorts that go greatest or latest first,
// desc=1 for A to Z).
export interface SortOption {
  /** What the page and the sheet call it: the sort, and ":reverse" for the other way round. */
  key: string
  /** The route's sort. */
  id: string
  label: string
  /** The route's desc: '' for the route's own direction. */
  desc: '' | '0' | '1'
}

function ways(id: string, label: string, reverse: string, desc: '0' | '1'): SortOption[] {
  return [{ key: id, id, label, desc: '' }, { key: `${id}:reverse`, id, label: reverse, desc }]
}
const one = (id: string, label: string): SortOption[] => [{ key: id, id, label, desc: '' }]

export const SORTS: readonly SortOption[] = [
  ...ways('rating', 'Highest rated', 'Lowest rated', '0'),
  ...ways('released', 'Newest first', 'Oldest first', '0'),
  ...ways('title', 'A to Z', 'Z to A', '1'),
]
export const MORE_SORTS: readonly SortOption[] = [
  ...ways('added', 'Recently added', 'Longest in the library', '0'),
  ...one('played', 'Most played'),
  ...one('favourites', 'Favourites'),
]
export const DEFAULT_SORT = 'rating'

/** Every sort of listGames: the Sort enum of crates/wittyplay/src/api/listing.rs, which a test checks this against. */
export const ROUTE_SORTS: readonly string[] = ['title', 'released', 'rating', 'added', 'played', 'favourites']

/** The option a page's sort and desc parameters name (the route's own direction when desc isn't one it knows). */
export function sortOptionOf(sort: string, desc: string): SortOption {
  const all = [...SORTS, ...MORE_SORTS]
  const id = sort || DEFAULT_SORT
  return all.find((o) => o.id === id && o.desc === (desc === '0' || desc === '1' ? desc : '') ) ?? all.find((o) => o.id === id) ?? all[0]
}
