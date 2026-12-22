// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A link to somewhere outside this view (another view or one of the app's own pages): the host opens it, the view has no
// address to link to. It looks and reads as a link, and is a button so it works from the keyboard and a remote.
import type { ReactNode } from 'react'
import { host } from '../../bridge'

type Target = { page: string } | { view: string }

export function OpenLink({ to, children }: { to: Target; children: ReactNode }) {
  return <a href="#" role="link" onClick={(e) => { e.preventDefault(); void host().navigate(to) }}>{children}</a>
}
