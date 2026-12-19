// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import type { ReactNode } from 'react'

/** The address as a web link, or nothing: only http and https are links. */
export const safeLink = (href?: string | null): string | null => {
  if (!href) return null
  try {
    const u = new URL(href.trim())
    return u.protocol === 'https:' || u.protocol === 'http:' ? u.href : null
  } catch { return null }
}

// A link to an address that came from outside, opening in a new tab (the host's frame decides where it opens). Anything that isn't a
// web address shows its words without the link.
export function WebLink({ href, className, children }: { href?: string | null; className?: string; children: ReactNode }) {
  const to = safeLink(href)
  if (!to) return <>{children}</>
  return <a className={className} href={to} target="_blank" rel="noopener noreferrer nofollow">{children}</a>
}
