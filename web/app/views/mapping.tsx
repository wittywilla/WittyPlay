// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The mapping view: choosing what a controller's buttons do by pressing them, and moving the buttons on the touch screen (page
// wittyplay-mapping). `params.item` opens one console's. The rest of the controllers is the app's own pages.
import { boot } from '../boot'
import { MappingScreen } from '../pages/Games'

void boot('/mapping', (hello) => <MappingScreen initial={typeof hello.params?.item === 'string' ? hello.params.item : undefined} />)
