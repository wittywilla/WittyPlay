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
import './host/base.css'
import { Waiting } from './Waiting'

/** Where a view starts: `params.path` (a path of the old routes, with its query) else the view's own first page. */
export const startPath = (params: Record<string, unknown> | undefined, fallback: string) =>
  typeof params?.path === 'string' && params.path.startsWith('/') ? params.path : fallback

// How long the first draw waits for what the person chose. What comes later still applies.
const CHOICES_MS = 4000
const soon = (p: Promise<unknown> | undefined) => Promise.race([Promise.resolve(p).catch(() => {}), new Promise((done) => setTimeout(done, CHOICES_MS))])

/** Starts a view in the page's own root. `view` gets the host's answer to hello; `before` is what it reads before it draws. */
export async function boot(first: string, view: (hello: Awaited<ReturnType<typeof start>>['hello']) => ReactNode, before?: () => Promise<void>) {
  formsInAView()
  const root = createRoot(document.getElementById('root')!)
  root.render(<Waiting words="Opening…" />)
  let close: (() => void) | undefined
  try {
    const h = await start()
    close = () => void h.close().catch(() => {})
    root.render(<Waiting words="Opening…" onBack={close} />)
    // The person's language, and which way it is written.
    const lang = h.hello.locale || 'en'
    document.documentElement.lang = lang
    document.documentElement.dir = /^(ar|dv|fa|he|ps|ur|yi)\b/i.test(lang) ? 'rtl' : 'ltr'
    // What the person chose, before anything is drawn with it. A host that can't give it leaves the defaults.
    await soon(openChoices(h.storage, h.hello.device, (e) => toast(`That choice is kept for this visit only: ${why(e)}`)))
    await soon(before?.())
    h.on('visibility', () => { void refreshChoices().catch(() => {}) })
    setTvMode(h.hello.device === 'tv')
    root.render(
      <MemoryRouter initialEntries={[startPath(h.hello.params, first)]}>
        <AppProvider hello={h.hello}>{view(h.hello)}</AppProvider>
      </MemoryRouter>,
    )
  } catch (e) {
    root.render(<div className="wp-empty" role="alert"><h2>This page needs the app around it</h2><p className="muted">{why(e)}</p><button type="button" className="btn" onClick={() => window.location.reload()}>Try again</button>{close && <button type="button" className="btn" onClick={close}>Back</button>}</div>)
  }
}
