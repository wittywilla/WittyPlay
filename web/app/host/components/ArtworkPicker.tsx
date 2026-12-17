// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useBinaryUrl } from '../../pictures'
import { artHue } from './common'
import { Button, Dialog, Field, Input, Notice, Spinner, Tabs, toast } from '../ui/index'

// The artwork picker: one window, over whatever opened it, for choosing a title's cover, backdrop or logo. A grid of what the
// sources have; a chosen one is marked; nothing changes until Apply, which closes it. A picture can also come from an address
// or a file (when the page gives `stage`). Simplified from the server's: no poster maker, no frame from the video.
export type PickerKind = { kind: string; label: string; shape: 'tall' | 'wide' | 'strip' | 'logo' }
export type PickerChoice = { url: string; sourceLabel: string; own?: boolean }
type Found = { candidates: PickerChoice[]; warnings: string[] }

export const ART_KINDS: PickerKind[] = [
  { kind: 'poster', label: 'Poster', shape: 'tall' },
  { kind: 'backdrop', label: 'Backdrop', shape: 'wide' },
  { kind: 'banner', label: 'Banner', shape: 'strip' },
  { kind: 'logo', label: 'Title logo', shape: 'logo' },
]

/** The names of the sources the artwork route reports by key. */
export const ART_SOURCE: Record<string, string> = { local: 'In the folder', tmdb: 'TMDB', tvdb: 'TheTVDB', tvmaze: 'TVmaze', anilist: 'AniList', current: 'In use', wittyinfo: 'The title’s .wittyinfo' }

const ADDRESS = /^https?:\/\/\S+$/i

// A picture: a web address as it is, a module route (a path, or a cache: name) through the bridge.
function Pic({ url, label }: { url: string; label: string }) {
  const web = /^https?:\/\//i.test(url)
  const made = useBinaryUrl(web || !url ? null : url.startsWith('/') ? url : '/' + url)
  const src = web ? url : made
  return src ? <img src={src} alt={label} loading="lazy" /> : <span className="ap-none" style={{ background: `hsl(${artHue(label || url)} 30% 25%)` }} aria-hidden="true" />
}

export default function ArtworkPicker({ kinds, start, current, load, apply, stage, onClose, title, note }: {
  kinds: PickerKind[]
  start?: string
  current: (kind: string) => string
  load: (kind: string) => Promise<Found>
  apply: (changes: Record<string, string>) => Promise<void>
  stage?: (kind: string, f: File) => Promise<string>
  frame?: () => Promise<string>
  onClose: () => void
  title?: string
  note?: ReactNode
  maker?: unknown
}) {
  const [kind, setKind] = useState(() => kinds.find((k) => k.kind === start)?.kind || kinds[0]?.kind || 'poster')
  const [found, setFound] = useState<Record<string, Found | 'failed'>>({})
  const [own, setOwn] = useState<Record<string, PickerChoice[]>>({})
  const [chosen, setChosen] = useState<Record<string, string>>({})
  const [address, setAddress] = useState('')
  const [busy, setBusy] = useState(false)
  const file = useRef<HTMLInputElement | null>(null)

  useEffect(() => {
    if (found[kind]) return
    let live = true
    load(kind).then((f) => { if (live) setFound((m) => ({ ...m, [kind]: f })) }, () => { if (live) setFound((m) => ({ ...m, [kind]: 'failed' })) })
    return () => { live = false }
  }, [kind]) // eslint-disable-line react-hooks/exhaustive-deps

  const shape = kinds.find((k) => k.kind === kind)?.shape || 'tall'
  const f = found[kind]
  const list: PickerChoice[] = [...(own[kind] || []), ...(f && f !== 'failed' ? f.candidates : [])]
  const now = current(kind)
  const pick = chosen[kind]
  const changed = Object.keys(chosen).length > 0

  const addOwn = (c: PickerChoice) => { setOwn((o) => ({ ...o, [kind]: [c, ...(o[kind] || [])] })); setChosen((m) => ({ ...m, [kind]: c.url })) }
  const save = async () => {
    setBusy(true)
    try { await apply(chosen); onClose() } catch (e) { toast((e as Error).message, 'danger') } finally { setBusy(false) }
  }

  return (
    <Dialog title={title || 'Choose artwork'} size="wide" className="ap" onClose={onClose}
      actions={<><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" busy={busy} disabled={!changed} onClick={() => void save()}>Apply</Button></>}>
      {kinds.length > 1 && <Tabs label="Kind of picture" value={kind} onChange={setKind} items={kinds.map((k) => ({ value: k.kind, label: k.label }))} />}
      {note}
      {f === 'failed' && <Notice tone="danger">The sources didn’t answer. Try again in a moment.</Notice>}
      {f && f !== 'failed' && f.warnings.map((w) => <Notice key={w} tone="warn">{w}</Notice>)}
      {!f && <Spinner />}
      {f && f !== 'failed' && (
        <ul className={'ap-grid ' + shape} role="listbox" aria-label="Pictures" data-nav-group>
          {list.length === 0 && <li className="muted">None found. Add one with an address{stage ? ' or a file' : ''}.</li>}
          {list.map((c, i) => {
            const on = (pick ?? now) === c.url
            return (
              <li key={c.url + i}>
                <button type="button" role="option" aria-selected={on} className={'ap-pic' + (on ? ' on' : '')} onClick={() => setChosen((m) => ({ ...m, [kind]: c.url }))}>
                  <Pic url={c.url} label={c.sourceLabel} />
                  <small>{c.own ? 'Yours' : c.sourceLabel}</small>
                </button>
              </li>
            )
          })}
        </ul>
      )}
      <div className="ap-add">
        <Field label="From an address" hint="A web address of a picture.">
          <Input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="https://" onKeyDown={(e) => { if (e.key === 'Enter' && ADDRESS.test(address.trim())) { addOwn({ url: address.trim(), sourceLabel: 'Your address', own: true }); setAddress('') } }} />
        </Field>
        <Button size="sm" disabled={!ADDRESS.test(address.trim())} onClick={() => { addOwn({ url: address.trim(), sourceLabel: 'Your address', own: true }); setAddress('') }}>Use this address</Button>
        {stage && (
          <>
            <input ref={file} type="file" accept="image/*" hidden onChange={(e) => {
              const picked = e.target.files?.[0]
              e.target.value = ''
              if (picked) void stage(kind, picked).then((url) => addOwn({ url, sourceLabel: 'Your file', own: true }), (err) => toast((err as Error).message, 'danger'))
            }} />
            <Button size="sm" onClick={() => file.current?.click()}>Choose a file…</Button>
          </>
        )}
      </div>
    </Dialog>
  )
}
