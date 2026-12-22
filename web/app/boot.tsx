// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What every view starts with: connect to the host, take on its look, and draw the view inside a router that lives in
// memory (a view has no address of its own: the old routes are paths of this router, and `params.path` of the hello,
// when the host gives one, says where to start).
import type { ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { MemoryRouter } from 'react-router-dom'
import { start, why } from './bridge'
import { AppProvider } from './host/state'
import { applyTheme, type Theme } from './theme'
import './host/base.css'

/** Where a view starts: `params.path` (a path of the old routes, with its query) else the view's own first page. */
export const startPath = (params: Record<string, unknown> | undefined, fallback: string) =>
  typeof params?.path === 'string' && params.path.startsWith('/') ? params.path : fallback

// A view's frame may not submit forms (it is sandboxed without allow-forms), and the browser drops the submission before any
// `submit` event is made. So a press of a form's submit button, which is also what Enter in a field does, hands the form its
// event here instead: every <form onSubmit> then works as written. Heard on the way down, as a dialog may stop a click there.
document.addEventListener('click', (e) => {
  const b = (e.target as Element | null)?.closest?.('button, input') as HTMLButtonElement | null
  const form = b?.form
  if (!b || !form || b.type !== 'submit' || b.disabled) return
  e.preventDefault()
  setTimeout(() => { if (form.noValidate || form.reportValidity()) form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true })) })
}, true)

/** Starts a view in the page's own root. `children` gets the host's answer to hello. */
export async function boot(first: string, view: (hello: Awaited<ReturnType<typeof start>>['hello']) => ReactNode) {
  const root = createRoot(document.getElementById('root')!)
  try {
    const h = await start()
    applyTheme(h.hello.theme)
    h.on('theme.changed', (p: unknown) => applyTheme(((p as { theme?: Theme } | undefined)?.theme ?? p) as Theme))
    root.render(
      <MemoryRouter initialEntries={[startPath(h.hello.params, first)]}>
        <AppProvider hello={h.hello}>{view(h.hello)}</AppProvider>
      </MemoryRouter>,
    )
  } catch (e) {
    root.render(<div className="wp-empty" role="alert"><h2>This page needs the app around it</h2><p className="muted">{why(e)}</p></div>)
  }
}
