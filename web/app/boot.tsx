// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What every view starts with: connect to the host, take on its look, and draw the view inside a router that lives in
// memory (a view has no address of its own: the old routes are paths of this router, and `params.path` of the hello,
// when the host gives one, says where to start).
import type { ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { MemoryRouter } from 'react-router-dom'
import { start, why } from './bridge'
import { formsInAView } from './forms'
import { AppProvider, toast } from './host/state'
import { setTvMode } from './host/tvmode/mode'
import { openChoices, refreshChoices } from './host/ui/userPrefs'
import { applyTheme, type Theme } from './theme'
import './host/base.css'

/** Where a view starts: `params.path` (a path of the old routes, with its query) else the view's own first page. */
export const startPath = (params: Record<string, unknown> | undefined, fallback: string) =>
  typeof params?.path === 'string' && params.path.startsWith('/') ? params.path : fallback

/** Starts a view in the page's own root. `children` gets the host's answer to hello. */
export async function boot(first: string, view: (hello: Awaited<ReturnType<typeof start>>['hello']) => ReactNode) {
  formsInAView()
  const root = createRoot(document.getElementById('root')!)
  try {
    const h = await start()
    applyTheme(h.hello.theme)
    // The person's language, and which way it is written.
    const lang = h.hello.locale || 'en'
    document.documentElement.lang = lang
    document.documentElement.dir = /^(ar|dv|fa|he|ps|ur|yi)\b/i.test(lang) ? 'rtl' : 'ltr'
    h.on('theme.changed', (p: unknown) => applyTheme(((p as { theme?: Theme } | undefined)?.theme ?? p) as Theme))
    // What the person chose, before anything is drawn with it. A host that can't give it leaves the defaults.
    await openChoices(h.storage, h.hello.device, (e) => toast(`That choice is kept for this visit only: ${why(e)}`)).catch(() => {})
    h.on('visibility', () => { void refreshChoices().catch(() => {}) })
    setTvMode(h.hello.device === 'tv')
    root.render(
      <MemoryRouter initialEntries={[startPath(h.hello.params, first)]}>
        <AppProvider hello={h.hello}>{view(h.hello)}</AppProvider>
      </MemoryRouter>,
    )
  } catch (e) {
    root.render(<div className="wp-empty" role="alert"><h2>This page needs the app around it</h2><p className="muted">{why(e)}</p><button type="button" className="btn" onClick={() => window.location.reload()}>Try again</button></div>)
  }
}
