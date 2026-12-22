// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { cloneElement, isValidElement, useId, useLayoutEffect, type ReactElement, type ReactNode } from 'react'
import { Input, Select, Textarea } from '../../ui/Field'
import { t } from '../../i18n'

// The building blocks of every settings page: a page header, section cards,
// rows (what a setting is and does on the left, its control on the right),
// switches, and a save bar that appears only when something has changed.
//
// A page's and a section's title is given in English, marked with tk('…'): it's shown translated, and a section's
// anchor (its id) stays the English one, so links and the settings search keep working in every language.

export function PageHead({ title, desc, actions }: { title: string; desc?: ReactNode; actions?: ReactNode }) {
  // The window's title names the page at once, not a moment after it arrives.
  useLayoutEffect(() => { document.title = title }, [title])
  return (
    <header className="set-head">
      <div><h1>{title}</h1>{desc && <p>{desc}</p>}</div>
      {actions && <div className="set-head-actions">{actions}</div>}
    </header>
  )
}

/** A section's id is its title in plain words, so a link can jump to it. */
export const sectionId = (title: string) => title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')

// A section's id is its title in plain words, so a link or a search result can jump to it. A module's group may
// come without a title (WittyPlay's first): it is a card with no heading, not a page that fails to draw (#763).
export function Section({ title, desc, actions, children, id }: { title?: string; desc?: ReactNode; actions?: ReactNode; children: ReactNode; id?: string }) {
  return (
    <section className="set-card" id={id || (title ? sectionId(title) : undefined)} aria-label={title || undefined}>
      {(title || desc || actions) && <header className="set-card-head">
        <div>{title && <h2>{title}</h2>}{desc && <p>{desc}</p>}</div>
        {actions && <div className="set-card-actions">{actions}</div>}
      </header>}
      <div className="set-card-body">{children}</div>
    </section>
  )
}

// A field on its own, the browser's or the app's own, which hand what they're given on to theirs.
const LONE_FIELDS = new Set<unknown>(['select', 'input', 'textarea', Select, Input, Textarea])

// stack: the control goes under the text (wide fields, groups of fields).
// The row's title and description name and describe its control for screen
// readers: a lone field is labelled by them directly, anything else is a
// group labelled by them.
export function Row({ label, desc, badge, children, stack, dim }: { label: ReactNode; desc?: ReactNode; badge?: ReactNode; children?: ReactNode; stack?: boolean; dim?: boolean }) {
  const id = useId()
  const labelId = id + 'l', descId = desc ? id + 'd' : undefined
  let ctl = children
  let group = true
  if (isValidElement(children) && LONE_FIELDS.has(children.type)) {
    const el = children as ReactElement<Record<string, unknown>>
    if (!el.props['aria-label'] && !el.props['aria-labelledby']) ctl = cloneElement(el, { 'aria-labelledby': labelId, 'aria-describedby': descId })
    group = false
  }
  return (
    <div className={'set-row' + (stack ? ' stack' : '') + (dim ? ' dim' : '')}>
      <div className="set-row-text">
        <div className="set-row-label" id={labelId}>{label}{badge && <span className="set-badge">{badge}</span>}</div>
        {desc && <div className="set-row-desc" id={descId}>{desc}</div>}
      </div>
      {children !== undefined && (group
        ? <div className="set-row-ctl" role="group" aria-labelledby={labelId} aria-describedby={descId}>{ctl}</div>
        : <div className="set-row-ctl">{ctl}</div>)}
    </div>
  )
}

export { Switch } from '../../ui/Field'

export function SaveBar({ dirty, busy, save, discard }: { dirty: boolean; busy: boolean; save: () => void; discard: () => void }) {
  if (!dirty) return null
  return (
    <div className="set-savebar" role="region" aria-label={t('Unsaved changes')}>
      <span><i className="set-dot" />{t('You have unsaved changes')}</span>
      <button className="btn ghost sm" onClick={discard} disabled={busy}>{t('Discard')}</button>
      <button className="btn primary sm" onClick={save} disabled={busy}>{busy ? t('Saving…') : t('Save changes')}</button>
    </div>
  )
}
