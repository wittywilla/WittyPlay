// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The couch view: the games library alone, full screen and large, with nothing that needs a mouse (/big, /big/library/:id,
// /big/game/:id, /big/consoles, /big/search, /big/settings). Leaving it, and starting a game, are the host's (shell/Outside.tsx).
import { Route } from 'react-router-dom'
import { boot } from '../boot'
import CouchMode from '../pages/games/Couch'
import { Routed } from '../shell/Outside'

void boot('/big', () => (
  <Routed inside={/^\/big(\/|$)/}>
    <Route path="/big/*" element={<CouchMode />} />
    <Route path="*" element={null} />
  </Routed>
))
