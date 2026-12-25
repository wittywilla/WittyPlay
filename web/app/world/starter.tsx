// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The free games that come with the package: an administrator adds them with one press, or takes them away again.
// Nothing shows where the package has none. The desktop app offers them on its own first screen.
import { useState } from 'react'
import { api } from '../api'
import { getConsoles } from '../pages/games/consoles'
import { Btn, forget, M, useAsk, useWorld } from './kit'

type Starter = { games: string[]; added: boolean }

export function StarterGames({ added, quiet }: { added: boolean; quiet?: boolean }) {
  const w = useWorld()
  const { data, retry } = useAsk<Starter>(w.admin && !w.app ? '/gaming/starter' : null)
  const [busy, setBusy] = useState(false)
  if (!data?.games.length || data.added !== added) return null
  const run = async () => {
    setBusy(true)
    try {
      await (added ? api.del(`${M}/gaming/starter`) : api.post(`${M}/gaming/starter`))
      w.say(added ? 'The starter games were removed.' : 'Added. The games appear here in a moment.')
      // The server reads the new library before the games show.
      await new Promise((done) => window.setTimeout(done, added ? 0 : 3000))
      await getConsoles(true).catch(() => {})
      forget()
      retry()
      w.section({ at: 'home' })
    } catch (e) {
      w.say((e as Error)?.message || 'That did not work. Try again.')
    }
    setBusy(false)
  }
  return added
    ? <Btn icon="exit" id="starter-remove" busy={busy} onClick={() => void run()}>Remove the starter games</Btn>
    : <Btn kind={quiet ? 'soft' : 'main'} first={!quiet} icon="play" id="starter-add" busy={busy} onClick={() => void run()}>{`Add ${data.games.length} free starter games`}</Btn>
}
