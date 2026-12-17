// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The store view: Games & emulators. One view with the old Settings sections as its paths (/gaming, /games-support,
// /emulators, /performance, /region-order, /console-photos); `params.section` of the page that places it picks one.
import { useEffect } from 'react'
import { useNavigate } from 'react-router-dom'
import { boot } from '../boot'
import CoresStore, { storePath } from '../pages/CoresStore'

function Open({ section }: { section: unknown }) {
  const go = useNavigate()
  useEffect(() => { if (section !== undefined) go(storePath(section), { replace: true }) }, []) // eslint-disable-line react-hooks/exhaustive-deps
  return null
}

void boot('/gaming', (hello) => {
  const p = hello.params as { section?: unknown; path?: unknown } | undefined
  return <><Open section={typeof p?.path === 'string' ? undefined : p?.section} /><CoresStore /></>
})
