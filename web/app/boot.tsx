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

// A view's frame is sandboxed without allow-forms: the browser drops a form's submission before any submit event, so a submit
// button and Enter in a field would do nothing. The form is sent the event here instead; every form handles it itself.
function sandboxedForms() {
  const submit = (form: HTMLFormElement) => form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }))
  const sends = (el: Element) => (el instanceof HTMLButtonElement || el instanceof HTMLInputElement) && el.type === 'submit'
  // Enter in a field of a form with a submit button arrives here too: the browser clicks that button.
  document.addEventListener('click', (e) => {
    const b = (e.target as Element).closest?.('button, input') as HTMLButtonElement | null
    if (!b || !sends(b) || !b.form || b.disabled || e.defaultPrevented) return
    e.preventDefault()
    submit(b.form)
  })
  document.addEventListener('keydown', (e) => {
    const field = e.target
    if (e.key !== 'Enter' || e.defaultPrevented || e.isComposing || !(field instanceof HTMLInputElement) || !field.form) return
    if ([...field.form.elements].some(sends)) return
    e.preventDefault()
    submit(field.form)
  })
}

/** Starts a view in the page's own root. `children` gets the host's answer to hello. */
export async function boot(first: string, view: (hello: Awaited<ReturnType<typeof start>>['hello']) => ReactNode) {
  sandboxedForms()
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
