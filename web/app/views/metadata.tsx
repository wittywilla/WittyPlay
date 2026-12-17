// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The metadata view: where the games' names, pictures, scores and age ratings come from (sources, their keys, their order,
// tests, looking every game up again, and the status of it).
import { boot } from '../boot'
import { PageHead } from '../host/pages/settings/ui'
import { GameSourcesSettings } from '../pages/GameMeta'

void boot('/', () => (
  <>
    <PageHead title="Game metadata" desc="Where your games' names, pictures, scores and age ratings come from, and the keys some sources need." />
    <GameSourcesSettings />
  </>
))
