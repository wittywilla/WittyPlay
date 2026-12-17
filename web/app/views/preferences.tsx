// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The preferences view: My game settings. How games are named, and how they look, sound and behave: for every game, a
// console or one game. It follows the person to every device.
import { boot } from '../boot'
import { PageHead } from '../host/pages/settings/ui'
import { GameSettingsPage } from '../pages/games/consoles'
import { LookSetting } from '../shell/playPads'
import { GameTitlesSetting } from '../pages/games/GameTitlesSetting'

void boot('/', () => (
  <>
    <PageHead title="My game settings" desc="How your games look, sound and behave. Set something for every game, for one console or, from a game’s own page, for one game. It follows you to every device." />
    <GameTitlesSetting />
    <LookSetting />
    <GameSettingsPage />
  </>
))
