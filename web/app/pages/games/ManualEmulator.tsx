// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useState } from 'react'
import { Spinner } from '../../host/components/common'
import { WebLink } from '../../host/components/WebLink'
import { toast } from '../../host/state'
import { Dialog, Field, Notice } from '../../host/ui/index'
import { emulatorsApi } from './emulatorsApi'
import type { CatalogueEntry, ManualView } from './emulatorsLogic'
import './emulators.css'
import './choices.css'

// Add an emulator you installed yourself: one WittyPlay never downloads (Ryujinx for the Switch,
// Lichii for the Switch 2). The administrator installs it from its own project, and here
// points the server at it, or lets it be found where it's usually installed or in the module's
// drop folder (the way in for a server in a container). The server checks it really is that
// emulator before adding it, and says its version.
const systemName = (s: string) => (s === 'linux' ? 'Linux' : s === 'darwin' ? 'macOS' : s === 'windows' ? 'Windows' : s)
const manualHelp = (v: ManualView, id: string) =>
  `It runs on ${systemName(v.system)}, as ${(v.programs || []).join(' or ')}.${v.dropFolder ? ` A server in a container sees only its own volumes: put the Linux build (its AppImage, or the unpacked folder) in ${v.dropFolder}, which is on the server’s /config volume, and it’s found by itself.` : ''}${v.file ? ` Without this page, name it in ${v.file} as {"${id}": "/path/to/it"}, and start the server again.` : ''}`

export default function ManualEmulatorDialog({ emulator, onClose, onAdded }: { emulator: CatalogueEntry; onClose: () => void; onAdded: () => void }) {
  const [view, setView] = useState<ManualView | null>(null)
  const [failed, setFailed] = useState('')
  const [program, setProgram] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => {
    let live = true
    emulatorsApi.manual(emulator.id).then((v) => { if (live) setView(v) }).catch((e) => { if (live) setFailed(e?.message || 'This couldn’t be loaded.') })
    return () => { live = false }
  }, [emulator.id])
  const add = async (path: string) => {
    setBusy(true)
    setError('')
    try {
      const v = await emulatorsApi.addManual(emulator.id, path)
      setView(v)
      toast(`${emulator.name} ${v.installed?.version && v.installed.version !== 'unknown' ? v.installed.version + ' ' : ''}added`)
      onAdded()
      onClose()
    } catch (e: any) {
      setError(e?.message || 'That couldn’t be added.')
    } finally { setBusy(false) }
  }
  return (
    <Dialog title={`Add ${emulator.name} you installed yourself`} size="wide" onClose={onClose}
      actions={<><button type="button" className="btn ghost" onClick={onClose}>Cancel</button>
        <button type="button" className="btn primary" disabled={busy || (!program.trim() && !view?.detected)} onClick={() => { void add(program.trim()) }}>{busy ? 'Checking…' : 'Add'}</button></>}>
      <div className="emu-dialog-body">
        {failed ? <Notice tone="danger">{failed}</Notice> : !view ? <Spinner /> : (
          <>
            <p>WittyPlay never downloads {emulator.name}. Install it yourself from its own project: <WebLink href={view.download}>{view.download}</WebLink>. Then add it here. The server checks it really is {emulator.name} before using it.</p>
            {view.notes && <p className="wp-choice-note">{view.notes}</p>}
            <p className={view.detected ? 'wp-choice-found' : 'wp-choice-note'}>
              {view.detected
                ? `Found: ${view.detected.program}${view.detected.version ? `, version ${view.detected.version}` : ''}. Leave the path empty to add this one.`
                : `Nothing was found where it’s usually installed${view.dropFolder ? ` or in ${view.dropFolder}` : ''}.`}
            </p>
            <Field label="Or its program, by its full path on the server" hint={manualHelp(view, emulator.id)} error={error || undefined}>
              <input className="input" value={program} placeholder={view.programs?.[0] ? `…/${view.programs[0]}` : ''} onChange={(e) => setProgram(e.target.value)} />
            </Field>
          </>
        )}
      </div>
    </Dialog>
  )
}
