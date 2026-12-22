// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import type { ReactNode } from 'react'
import { host } from '../../bridge'

// The way into a guide from the page it's about. `to` is a guide and perhaps a part of it ("games#needs-a-look"); the host opens
// its help page (witty.navigate).
export function HelpLink({ to, children }: { to: string; newTab?: boolean; children: ReactNode }) {
  const go = (e: { preventDefault: () => void }) => { e.preventDefault(); void host().navigate({ page: 'help', params: { to } }).catch(() => {}) }
  return <a className="help-inline" href={'#/help/' + to} onClick={go}>{children}</a>
}
