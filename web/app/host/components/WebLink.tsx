// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import type { AnchorHTMLAttributes, ReactNode } from 'react'
import { host, why } from '../../bridge'
import { toast } from '../state'

/** The address as a web link, or nothing: only http and https are links. */
export const safeLink = (href?: string | null): string | null => {
  if (!href) return null
  try {
    const u = new URL(href.trim())
    return u.protocol === 'https:' || u.protocol === 'http:' ? u.href : null
  } catch { return null }
}

/** Asks the app to open a web address in the system browser (witty.open): a view's frame can't open one itself. */
export function openOutside(url: string): void {
  void host().open({ url }).then(
    (r: { opened: boolean }) => { if (!r.opened) toast('The app didn’t open that link.') },
    (e: unknown) => toast(why(e)),
  )
}

// A link to an address that came from outside. Anything that isn't a web address shows its words without the link.
export function WebLink({ href, className, children, ...more }: { href?: string | null; className?: string; children: ReactNode } & Omit<AnchorHTMLAttributes<HTMLAnchorElement>, 'href' | 'onClick'>) {
  const to = safeLink(href)
  if (!to) return <>{children}</>
  return <a {...more} className={className} href={to} rel="noopener noreferrer nofollow" onClick={(e) => { e.preventDefault(); openOutside(to) }}>{children}</a>
}
