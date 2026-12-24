// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { api, ApiError, upload } from '../api'
import { host, why } from '../bridge'
import { Spinner } from '../host/components/common'
import LegalNote from '../host/components/LegalNote'
import { toast } from '../host/state'
import './customCores.css'

// What changes a custom core's program: turning them on, testing one to add or to replace another, approving a changed file,
// going back a version and adding files. Each takes the person's password. The app around this page asks for it and gives it to
// the server with the call: this page never sees one. The rest of custom cores is the app's own pages (screens.json,
// wittyplay-custom and those it opens).

const M = '/modules/wittyplay/gaming/custom'
const RUNS_AS_CODE = 'A core is a program, and it runs on this server whenever someone plays. It runs boxed in, in a process of its own. A box can have holes, so only add cores you trust.'

type Core = { id: string; name: string; versions: { sha256: string; version: string }[] }
type Status = { enabled: boolean; canEnable: boolean; locked?: boolean; libraryExt: string; maxUploadMB: number; cores: Core[]; placed: { key: string; name: string; folder: string; size: number; refuse?: string }[] }
type Staged = { token: string; report: { name: string } }

const toPage = (page: string, params?: Record<string, string>) => host().navigate({ page, ...(params && { params }) })

/** What a refusal says. An app that has no way to ask for the password gets a plain sentence. */
const refusal = (e: unknown) =>
  e instanceof ApiError && e.status === 403 && /confirm-password/.test(`${e.code} ${e.message}`)
    ? 'This takes your password, and this app didn’t ask for it. Nothing was changed.'
    : why(e)

const query = (o: Record<string, string>) => {
  const p = new URLSearchParams(Object.entries(o).filter(([, v]) => v))
  return `?${p}`
}

/** A form with one button that does the work, and says what went wrong. */
function Ask({ title, action, ready, run, children }: { title: string; action: string; ready: boolean; run: () => Promise<unknown>; children: ReactNode }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const go = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError('')
    try { await run() } catch (x) { setError(refusal(x)); setBusy(false) }
  }
  return (
    <form className="custom-ask" onSubmit={(e) => void go(e)} aria-busy={busy}>
      <h1>{title}</h1>
      {children}
      {error && <p className="custom-fail" role="alert">{error}</p>}
      <div className="custom-ask-actions">
        <button type="button" className="btn ghost" disabled={busy} onClick={() => { void host().close() }}>Cancel</button>
        <button type="submit" className="btn primary" disabled={busy || !ready}>{busy ? 'Working…' : action}</button>
      </div>
      <p className="muted" role="status">{busy ? 'A core is loaded once, boxed in, before anything is kept. This can take a minute.' : 'This asks for your password.'}</p>
    </form>
  )
}

function Add({ how, core, status }: { how: string; core: Core | undefined; status: Status }) {
  const [file, setFile] = useState<File | null>(null)
  const [url, setUrl] = useState('')
  const [sha256, setSha] = useState('')
  const [way, placed = ''] = how.split('~', 2)
  const [picked, setPicked] = useState(placed)
  const replaces = core?.id ?? ''
  const sum = sha256.trim().toLowerCase()
  const tooBig = !!file && file.size > status.maxUploadMB * (1 << 20)
  const ready = (way === 'file' ? !!file && !tooBig : way === 'address' ? /^https?:\/\/\S+$/i.test(url.trim()) : !!picked) && (!sum || /^[0-9a-f]{64}$/.test(sum))
  const run = async () => {
    const s = way === 'file'
      ? await upload<Staged>('POST', `${M}/staged/upload${query({ name: file!.name, replaces, sha256: sum })}`, file!)
      : way === 'address'
        ? await api.post<Staged>(`${M}/staged/url`, { url: url.trim(), sha256: sum, replaces })
        : await api.post<Staged>(`${M}/staged/placed`, { key: picked, replaces })
    await toPage('wittyplay-custom-approve', { item: s.token, name: s.report.name })
  }
  return (
    <Ask title={core ? `Replace ${core.name}` : 'Add a core'} action="Test this core" ready={ready} run={run}>
      <p className="custom-warning" role="note">{RUNS_AS_CODE}</p>
      {way === 'file' && (
        <label className="custom-field">The core
          <input type="file" className="input" accept={`${status.libraryExt},.zip`} aria-describedby="core-file" onChange={(e) => setFile(e.target.files?.[0] ?? null)} />
          <small id="core-file" className="muted">A {status.libraryExt} file, or a .zip of one with its .info file. {status.maxUploadMB} MB at most.{tooBig && <b> This one is larger.</b>}</small>
        </label>
      )}
      {way === 'address' && (
        <label className="custom-field">Its address
          <input type="url" className="input" inputMode="url" autoComplete="off" placeholder="https://" value={url} onChange={(e) => setUrl(e.target.value)} />
        </label>
      )}
      {way === 'placed' && (
        <fieldset className="custom-field">
          <legend>In the cores folder</legend>
          {status.placed.map((p) => (
            <label key={p.key} className="custom-placed">
              <input type="radio" name="placed" disabled={!!p.refuse} checked={picked === p.key} onChange={() => setPicked(p.key)} />
              <span><b>{p.name}</b><small className="muted">{p.refuse || p.folder}</small></span>
            </label>
          ))}
          {status.placed.length === 0 && <p className="muted">There is nothing in the cores folder to add.</p>}
        </fieldset>
      )}
      {way !== 'placed' && (
        <label className="custom-field">Its SHA-256, if its authors give one
          <input className="input" autoComplete="off" spellCheck={false} maxLength={64} value={sha256} onChange={(e) => setSha(e.target.value)} />
          <small className="muted">A file that doesn’t match it isn’t added.</small>
        </label>
      )}
      <LegalNote kind="cores" />
    </Ask>
  )
}

/** `what` is the page's $of: on, file, address, placed~<file>, reapprove, rollback~<version> or files. `id` is the core it is about. */
export default function CustomCores({ what, id }: { what: string; id: string }) {
  const [status, setStatus] = useState<Status | null>(null)
  const [error, setError] = useState('')
  const [files, setFiles] = useState<File | null>(null)
  const load = () => { setError(''); api.get<Status>(M).then(setStatus).catch((e) => setError(why(e))) }
  useEffect(load, [])
  if (error) {
    return (
      <div className="custom-ask">
        <p className="custom-fail" role="alert">{error}</p>
        <div className="custom-ask-actions">
          <button type="button" className="btn ghost" onClick={() => { void host().close() }}>Close</button>
          <button type="button" className="btn primary" onClick={load}>Try again</button>
        </div>
      </div>
    )
  }
  if (!status) return <Spinner />

  const core = status.cores.find((c) => c.id === id)
  const back = (note: string) => { toast(note); return core ? toPage('wittyplay-custom-core', { item: core.id, name: core.name }) : toPage('wittyplay-custom') }
  const [does, which = ''] = what.split('~', 2)

  if (does === 'on') {
    return (
      <Ask title="Turn on custom cores" action="Turn them on" ready={status.canEnable && !status.locked} run={async () => { await api.put(`${M}/enabled`, { enabled: true }); await back('Custom cores are on') }}>
        <p className="custom-warning" role="note">{RUNS_AS_CODE}</p>
        <p>Nobody here has checked a core you add. It says for itself what it is and what it is licensed for.</p>
        {status.locked && <p role="alert">Custom cores are off on this server. To allow them, start the server with <code>--gaming-custom-cores</code>, or put <code>gaming-custom-cores = true</code> in its config file.</p>}
      </Ask>
    )
  }
  if (['file', 'address', 'placed'].includes(does) && (!id || core)) return <Add how={what} core={core} status={status} />
  if (!core) return <p className="custom-fail" role="alert">That core isn’t here any more.</p>
  if (does === 'reapprove') {
    return (
      <Ask title={`Approve ${core.name} again`} action="Test and approve" ready run={async () => { await api.post(`${M}/cores/${encodeURIComponent(core.id)}/reapprove`); await back('Tested and approved') }}>
        <p className="custom-warning" role="note">Its file has changed since it was approved. Only do this if you changed it yourself. {RUNS_AS_CODE}</p>
      </Ask>
    )
  }
  if (does === 'rollback') {
    const version = core.versions.find((v) => v.sha256 === which)
    return (
      <Ask title={`Go back to an older ${core.name}`} action="Test and go back" ready={!!version} run={async () => { await api.post(`${M}/cores/${encodeURIComponent(core.id)}/rollback`, { sha256: which }); await back('Back on that version') }}>
        <p>{version ? `It goes back to ${version.version || 'that version'}, which is tested again first.` : 'That version isn’t kept any more.'} Save states made with a newer version may not load in an older one. The game’s own saves usually do.</p>
      </Ask>
    )
  }
  return (
    <Ask title={`Add files to ${core.name}`} action="Add" ready={!!files} run={async () => {
      const r = await upload<{ kept?: string[] }>('POST', `${M}/cores/${encodeURIComponent(core.id)}/files${query({ name: files!.name })}`, files!)
      await back(r.kept?.length ? `Added. ${r.kept.length} already in the BIOS folder and left alone` : 'Added')
    }}>
      <label className="custom-field">The file
        <input type="file" className="input" accept=".info,.zip" aria-describedby="more-files" onChange={(e) => setFiles(e.target.files?.[0] ?? null)} />
        <small id="more-files" className="muted">An .info file describes the core. A .zip can hold assets/ for the core’s own folder and system/ for the BIOS folder, where nothing already there is replaced.</small>
      </label>
    </Ask>
  )
}
