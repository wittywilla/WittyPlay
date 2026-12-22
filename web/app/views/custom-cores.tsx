// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The custom-cores view: the parts of custom cores that take the password or a file (page wittyplay-custom-add). `params.of` says
// what to do and `params.item` the core it is about.
import { boot } from '../boot'
import CustomCores from '../pages/CustomCores'

const word = (v: unknown) => (typeof v === 'string' ? v : '')

void boot('/', (hello) => <CustomCores what={word(hello.params?.of) || 'file'} id={word(hello.params?.item)} />)
