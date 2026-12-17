// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The store view's pages: what this server plays, in one place. Consoles and their cores (installs, updates, custom cores
// and consoles, BIOS files, region order, performance, streaming), what each console plays here and why not, standalone
// emulators (installs, firmware, controllers, every setting) and console photos. The view has no address of its own: these
// are the paths of its router, and the page that placed it says which to open first (`params.section`).
import { lazy, Suspense, useEffect, useState } from 'react'
import { Navigate, Route, Routes, useLocation } from 'react-router-dom'
import { api } from '../api'
import { useApp } from '../host/state'
import { Tabs } from '../host/ui'
import { Spinner } from '../host/ui/Surface'
import { PageHead } from '../host/pages/settings/ui'
import GamingSettings from './settings/Gaming'
import RegionOrder from './settings/RegionOrder'
import { PerformanceSetting } from './settings/Performance'

const EmulatorsSettings = lazy(() => import('./settings/Emulators'))
const GamesSupport = lazy(() => import('./settings/GamesSupport'))
const ConsolePhotos = lazy(() => import('./settings/ConsolePhotos'))

/** The sections of the store view, as `params.section` of the page that places it names them. */
export const STORE_SECTIONS = ['gaming', 'games-support', 'emulators', 'performance', 'region-order', 'console-photos'] as const
export type StoreSection = (typeof STORE_SECTIONS)[number]

/** The path a section opens at. An unknown or missing section opens the first. */
export const storePath = (section: unknown): string => '/' + (STORE_SECTIONS.find((s) => s === section) ?? 'gaming')

// Region order on its own: the same list Consoles & cores shows, read and saved here.
function RegionOrderPage() {
  const [saved, setSaved] = useState<string | undefined>()
  const [ready, setReady] = useState(false)
  useEffect(() => {
    api.get<Record<string, string>>('/modules/wittyplay/gaming/settings').then((s) => setSaved(s.gamingRegionOrder)).catch(() => {}).finally(() => setReady(true))
  }, [])
  if (!ready) return <Spinner />
  return <RegionOrder saved={saved} onSave={async (order) => { await api.put('/modules/wittyplay/gaming/settings', { gamingRegionOrder: order }) }} />
}

function PerformancePage() {
  return <><PageHead title="Performance" desc="How strong this server is: the standard every emulator starts with." /><PerformanceSetting /></>
}

export default function CoresStore() {
  const { user } = useApp()
  const admin = !!user?.isAdmin
  const at = useLocation().pathname
  // What this server plays is for everyone; installing and choosing is the administrator's.
  const items = [
    ...(admin ? [{ value: '/gaming', label: 'Consoles & cores', to: '/gaming' }] : []),
    { value: '/games-support', label: 'What this server plays', to: '/games-support' },
    ...(admin ? [{ value: '/emulators', label: 'Standalone emulators', to: '/emulators' }, { value: '/console-photos', label: 'Console photos', to: '/console-photos' }] : []),
  ]
  const tab = items.find((i) => i.value === at)?.value ?? (at === '/performance' || at === '/region-order' ? '/gaming' : items[0].value)
  return (
    <div className="wplay-store">
      <h1>Cores &amp; emulators</h1>
      <Tabs value={tab} items={items} label="Cores and emulators" panelId="wplay-store-panel" />
      <div id="wplay-store-panel" role="tabpanel">
        <Suspense fallback={<Spinner />}>
          <Routes>
            <Route path="/gaming" element={admin ? <GamingSettings /> : <Navigate to="/games-support" replace />} />
            <Route path="/games-support" element={<GamesSupport />} />
            <Route path="/emulators" element={admin ? <EmulatorsSettings /> : <Navigate to="/games-support" replace />} />
            <Route path="/performance" element={admin ? <PerformancePage /> : <Navigate to="/games-support" replace />} />
            <Route path="/region-order" element={admin ? <RegionOrderPage /> : <Navigate to="/games-support" replace />} />
            <Route path="/console-photos" element={admin ? <><PageHead title="Console photos" desc="Pictures of each console for the Consoles page, from Wikimedia Commons." /><ConsolePhotos /></> : <Navigate to="/games-support" replace />} />
            <Route path="*" element={<Navigate to={items[0].to} replace />} />
          </Routes>
        </Suspense>
      </div>
    </div>
  )
}
