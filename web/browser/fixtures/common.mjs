// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Made-up games and consoles, and the answers most pages need. Nothing here names a real game or console.

export const GAMES = Array.from({ length: 6 }, (_, i) => ({ id: 301 + i, title: `Test game ${i + 1}`, console: i % 2 ? 'gb' : 'nes', kind: 'game', poster: 'x', updatedAt: 1, year: 1990 + i }))

export const console_ = (id, name, short, more = {}) => ({ id, name, short, ready: true, count: 3, installed: [], standaloneEmulators: [], cores: [], playsOn: '', ...more })

export const CONSOLES = [console_('nes', 'Test console A', 'A'), console_('gb', 'Test console B', 'B')]

export const LIBRARIES = [{ id: 7, name: 'Games', type: 'games' }]
