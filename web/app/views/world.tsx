// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The world view: all of WittyPlay in one window, from Home to a game being played (../world). Its hello params say where it
// opens: { at, item, console }.
import { boot } from '../boot'
import { World } from '../world/World'
import { openLook } from '../world/look'
import '../world/world.css'

void boot('/', (hello) => <World hello={hello} />, openLook)
