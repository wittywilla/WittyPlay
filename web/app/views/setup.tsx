// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The setup view: the first-run Games step. Continuing closes the view with { done: true }; Back closes it with nothing.
// "Add another folder" opens the host's libraries settings.
import { boot } from '../boot'
import { host } from '../bridge'
import type { StepProps } from '../host/pages/setup/parts'
import { Games } from '../pages/setup/Games'

void boot('/', (hello) => {
  const p = (hello.params ?? {}) as { info?: unknown }
  const step = { info: p.info ?? {}, next: () => void host().close({ done: true }), back: () => void host().close() } as unknown as StepProps
  return <Games {...step} added={[]} goTo={() => void host().navigate({ page: 'libraries' })} />
})
