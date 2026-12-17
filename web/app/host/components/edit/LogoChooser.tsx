// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useRef, useState } from 'react'
import { api, upload } from '../../api'
import { useApp } from '../../state'
import { Button, Dialog, Notice, toast } from '../../ui/index'
import { forgetLogos, logoVariant, lookupLogo, useLogoImage, type LogoInfo, type LogoKind } from '../BrandLogo'

// Changing a logo: look at the one this server has, upload your own (a PNG, SVG or JPEG), or take it away. Simplified from the
// server's: no search of the logo sources, which is the host's own page (Settings, Metadata agents, Logos).

function Chooser({ logo, onClose, onChanged }: { logo: LogoInfo; onClose: () => void; onChanged: () => void }) {
  const src = useLogoImage(logo.has ? logo : null, logo.opaque ? 'original' : logoVariant())
  const file = useRef<HTMLInputElement | null>(null)
  const [busy, setBusy] = useState(false)
  const [said, setSaid] = useState('')
  const run = async (what: () => Promise<unknown>, done: string) => {
    setBusy(true); setSaid('')
    try { await what(); toast(done, 'ok'); onChanged(); onClose() } catch (e) { setSaid((e as Error).message) } finally { setBusy(false) }
  }
  return (
    <Dialog title={logo.name} onClose={onClose} actions={<Button variant="ghost" onClick={onClose}>Close</Button>}>
      <div className="logo-now">{src ? <img src={src} alt={'Logo of ' + logo.name} /> : <span className="muted">No logo. The name shows instead.</span>}</div>
      {logo.credit && <p className="muted">{logo.credit}</p>}
      {said && <Notice tone="danger">{said}</Notice>}
      <input ref={file} type="file" accept="image/png,image/svg+xml,image/jpeg,image/webp" hidden onChange={(e) => {
        const f = e.target.files?.[0]
        e.target.value = ''
        if (f) void run(() => upload('PUT', `/logos/${logo.id}/upload`, f), 'Logo changed')
      }} />
      <div className="actions-row">
        <Button busy={busy} onClick={() => file.current?.click()}>Upload your own…</Button>
        {logo.has && <Button variant="danger" busy={busy} onClick={() => void run(() => api.del(`/logos/${logo.id}`), 'Logo removed')}>Remove</Button>}
      </div>
    </Dialog>
  )
}

// A button for any screen that shows a logo. It's only there for an administrator.
export function ChangeLogoButton({ kind, name, label: given, variant = 'ghost', size = 'sm', onChanged }: { kind: LogoKind; name: string; label?: string; variant?: 'ghost' | 'primary'; size?: 'sm'; onChanged?: () => void }) {
  const { user } = useApp()
  const [logo, setLogo] = useState<LogoInfo | null>(null)
  if (!user?.isAdmin || !name.trim()) return null
  const label = given || 'Change logo'
  return (
    <>
      <Button size={size} variant={variant} aria-label={`${label}: ${name}`} onClick={() => { forgetLogos(); void lookupLogo(kind, name).then(setLogo) }}>{label}</Button>
      {logo?.id && <Chooser logo={logo} onClose={() => setLogo(null)} onChanged={() => { forgetLogos(); onChanged?.() }} />}
    </>
  )
}
