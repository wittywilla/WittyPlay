// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The controllers view: controller setup and the touch layout editor. `params.console` opens one console's.
import { boot } from '../boot'
import { ControllersScreen } from '../pages/Games'

void boot('/controllers', (hello) => <ControllersScreen initial={typeof hello.params?.console === 'string' ? hello.params.console : undefined} />)
