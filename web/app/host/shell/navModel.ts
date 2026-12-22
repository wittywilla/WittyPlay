// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The menu's entry shape, and which entry is WittyPlay's own.
export type NavItem = { id: string; label: string; to: string; end?: boolean; kind?: string; icon?: string; placement?: string; screen?: string; drawer?: boolean }

export const PLAY_ROUTE = '/page/wittyplay-online'
export const isPlayEntry = (it: NavItem) => it.to === PLAY_ROUTE || it.to.startsWith(PLAY_ROUTE + '?')
