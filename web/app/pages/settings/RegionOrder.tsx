// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, type Library } from '../../host/api'
import { IconDown, IconUp } from '../../host/icons'
import { Section } from '../../host/pages/settings/ui'
import { toast, useApp } from '../../host/state'
import { SwitchRow } from './SwitchRow'
import './regionorder.css'

// Which version of a game comes first. A list with buttons rather than dragging, so a
// keyboard, a TV remote and a screen reader get the same thing as a mouse.

const REGIONS: { id: string; name: string }[] = [
  { id: 'usa', name: 'USA and Canada' },
  { id: 'europe', name: 'Europe' },
  { id: 'australia', name: 'Australia' },
  { id: 'japan', name: 'Japan' },
  { id: 'asia', name: 'Korea, China and the rest of Asia' },
  { id: 'brazil', name: 'Brazil' },
]

const nameOf = (id: string) => REGIONS.find((r) => r.id === id)?.name || id

// What's saved may leave some out, or be from a version with fewer regions.
function orderOf(saved: string[]): string[] {
  const known = REGIONS.map((r) => r.id)
  const out = saved.filter((s, i, all) => known.includes(s) && all.indexOf(s) === i)
  return [...out, ...known.filter((id) => !out.includes(id))]
}

type Save = (order: string[]) => Promise<void> | void

function OrderList({ saved, onSave }: { saved: string[]; onSave: Save }) {
  const [order, setOrder] = useState(() => orderOf(saved))
  const [said, setSaid] = useState('')
  const list = useRef<HTMLOListElement>(null)
  const [moved, setMoved] = useState<{ id: string; by: number } | null>(null)
  // Saved once the moves stop, as each change goes over the games libraries again.
  const waiting = useRef<{ timer: number; order: string[] } | null>(null)
  const save = useRef(onSave)
  save.current = onSave
  const flush = () => {
    if (!waiting.current) return
    clearTimeout(waiting.current.timer)
    void save.current(waiting.current.order)
    waiting.current = null
  }
  useEffect(() => flush, [])
  // The button that was pressed may have just reached the end of the list and gone out of
  // use, and focus mustn't fall off the page with it.
  useEffect(() => {
    if (!moved) return
    const row = list.current?.querySelector<HTMLElement>(`[data-region="${moved.id}"]`)
    const again = row?.querySelector<HTMLButtonElement>(moved.by < 0 ? '.ro-up' : '.ro-down')
    const other = row?.querySelector<HTMLButtonElement>(moved.by < 0 ? '.ro-down' : '.ro-up')
    ;(again && !again.disabled ? again : other)?.focus()
  }, [moved])
  const move = (id: string, by: number) => {
    const from = order.indexOf(id)
    const to = from + by
    if (to < 0 || to >= order.length) return
    const next = [...order]
    next.splice(from, 1)
    next.splice(to, 0, id)
    setOrder(next)
    setSaid(`${nameOf(id)} moved to number ${to + 1} of ${next.length}.`)
    setMoved({ id, by })
    if (waiting.current) clearTimeout(waiting.current.timer)
    waiting.current = { order: next, timer: window.setTimeout(flush, 1500) }
  }
  return (
    <>
      <ol className="ro-list" ref={list}>
        {order.map((id, i) => (
          <li key={id} data-region={id} className="ro-row">
            <span className="ro-num" aria-hidden="true">{i + 1}</span>
            <span className="ro-name">{nameOf(id)}</span>
            <button type="button" className="btn sm ghost ro-up" disabled={i === 0} aria-label={`Move ${nameOf(id)} up`} onClick={() => move(id, -1)}><IconUp size={20} /></button>
            <button type="button" className="btn sm ghost ro-down" disabled={i === order.length - 1} aria-label={`Move ${nameOf(id)} down`} onClick={() => move(id, 1)}><IconDown size={20} /></button>
          </li>
        ))}
      </ol>
      <p className="sr-only" role="status" aria-live="polite">{said}</p>
    </>
  )
}

// One library's order: the server's until it's given its own, which starts as the server's.
type LibraryOrder = { order: string[] | null; server: string[] }

function LibraryRegionOrder({ library }: { library: Library }) {
  const at = `/modules/wittyplay/libraries/${library.id}/region-order`
  const [state, setState] = useState<LibraryOrder | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const load = useCallback(() => {
    setError('')
    api.get<LibraryOrder>(at).then(setState, (e) => setError(e.message))
  }, [at])
  useEffect(load, [load])
  const save = async (order: string[] | null) => {
    try { return await api.put<LibraryOrder>(at, { order }) } catch (e: any) { toast(e.message); return null }
  }
  if (error) return <p role="alert">{error} <button type="button" className="btn sm" onClick={load}>Try again</button></p>
  if (!state) return <p className="muted" role="status">Reading {library.name}’s order…</p>
  const follow = async (on: boolean) => {
    setBusy(true)
    const now = await save(on ? null : orderOf(state.server))
    if (now) setState(now)
    setBusy(false)
  }
  return (
    <>
      <SwitchRow name="Use the server’s order" more={state.order ? `${library.name} has its own` : orderOf(state.server).map(nameOf).join(', ')} checked={!state.order} disabled={busy} onChange={(on) => void follow(on)} />
      {state.order && <OrderList saved={state.order} onSave={async (order) => { await save(order) }} />}
    </>
  )
}

export default function RegionOrder({ saved, onSave }: { saved?: string; onSave: (order: string) => Promise<void> | void }) {
  const libraries = useApp().libraries.filter((l) => l.type === 'games')
  const [chosen, setChosen] = useState('')
  const library = libraries.find((l) => String(l.id) === chosen)
  // Leaving the server's list for a library's and coming back shows what was saved meanwhile.
  const [server, setServer] = useState(saved)
  useEffect(() => setServer(saved), [saved])
  return (
    <Section title="Which version comes first" desc="When there’s more than one version of a game, this decides which one its tile leads with, which file of an archive plays, and whose names and pictures are used. Anywhere not listed comes last.">
      {libraries.length > 0 && (
        <label className="ro-for">For
          <select className="select" value={library ? chosen : ''} onChange={(e) => setChosen(e.target.value)}>
            <option value="">Every games library</option>
            {libraries.map((l) => <option key={l.id} value={l.id}>{l.name}</option>)}
          </select>
        </label>
      )}
      {library
        ? <LibraryRegionOrder key={library.id} library={library} />
        : <OrderList saved={(server || '').split(',').map((r) => r.trim())} onSave={(order) => { setServer(order.join(',')); return onSave(order.join(',')) }} />}
      <p className="muted">Changing this goes over {library ? library.name : 'the games libraries that have no order of their own'} again. A game someone has already played, or given a title of their own, keeps the version it has, as their saves belong to it.</p>
    </Section>
  )
}
