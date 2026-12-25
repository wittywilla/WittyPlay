// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A view that waits for an answer says so, never a blank screen or a spinner alone: what it is doing, after a while that
// it is slow, and a way back.
import { useEffect, useState } from 'react'
import { Spinner } from './host/ui/Surface'

export const SLOW_MS = 8000

export function Waiting({ words, onBack }: { words: string; onBack?: () => void }) {
  const [slow, setSlow] = useState(false)
  useEffect(() => { const t = window.setTimeout(() => setSlow(true), SLOW_MS); return () => window.clearTimeout(t) }, [])
  return (
    <div className="wp-empty" role="status">
      <Spinner />
      <p>{words}</p>
      {slow && <p className="muted">This is taking longer than usual. The server may be busy or out of reach.</p>}
      {slow && <button type="button" className="btn" onClick={() => window.location.reload()}>Try again</button>}
      {onBack && <button type="button" className="btn" onClick={onBack}>Back</button>}
    </div>
  )
}
