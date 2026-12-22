// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useState } from 'react'
import { api } from '../api'
import { host } from '../bridge'
import type { GameMetaStatus, GameSource } from '../gameTypes'
import { IconCheck, IconDown, IconRefresh, IconUp } from '../host/icons'
import { toast } from '../host/state'
import { LoadError, Spinner } from '../host/components/common'
import { ask } from '../host/ui/index'
import { Row, Section, Switch } from '../host/pages/settings/ui'
import { WebLink } from '../host/components/WebLink'

// What's known about a game, and where it comes from: its ratings and pictures, fixing
// a wrong match, and choosing sources and keys. Shared by the game's page, the library
// page, Settings and the setup wizard. Everything here is WittyPlay's work on the server: pictures
// come through the server, and a source's address or key never reaches this page.

// ---------------------------------------------------------------- the library page

// ---------------------------------------------------------------- keys

// A source's keys are WittyPlay's secrets on this server. A view can neither read nor write them: an administrator types
// them on the server's own Settings page (Game metadata), and no key ever passes through here.
// GET /modules/wittyplay/gamemeta/sources says only which of a source's fields are saved.
export const openKeySettings = () => host().navigate({ page: 'module-settings', params: { module: 'wittyplay' } })

// Which of a source's keys are saved, the way to the page they are typed on, and a test that says plainly whether
// the saved ones work.
export function GameKeyFields({ source }: { source: GameSource }) {
  const [state, setState] = useState<{ ok?: boolean; msg?: string; busy?: boolean }>({})
  const fields = source.fields.filter((f) => !f.hint || source.unavailable)
  const test = async () => {
    setState({ busy: true })
    try {
      const r = await api.post<{ ok: boolean; error?: string; message?: string }>(`/modules/wittyplay/gamemeta/sources/${source.id}/test`, { fields: {} })
      setState({ ok: r.ok, msg: r.ok ? r.message : r.error })
    } catch (e: any) { setState({ ok: false, msg: e.message }) }
  }
  const canTest = fields.every((f) => f.hint || source.saved.includes(f.setting))
  return (
    <div className="gm-key">
      {source.keyUrl && <p><WebLink href={source.keyUrl}>Get a key</WebLink> · {source.cost}</p>}
      {source.unavailable && <div className="set-note bad">{source.unavailable}</div>}
      {source.steps && <ol className="op-steps">{source.steps.map((s, i) => <li key={i}>{s}</li>)}</ol>}
      <ul className="gm-key-saved" aria-label={`Keys for ${source.name}`}>
        {fields.map((f) => <li key={f.setting}>{f.label}: {source.saved.includes(f.setting) ? 'saved' : 'not saved'}</li>)}
      </ul>
      <div className="gm-key-fields">
        <button type="button" className="btn" onClick={() => { void openKeySettings() }}>Enter keys in Settings</button>
        <button type="button" className="btn" disabled={!canTest || state.busy} onClick={test}>{state.busy ? 'Testing…' : 'Test'}</button>
      </div>
      {state.msg && <div className={'set-note ' + (state.ok ? 'ok' : 'bad')} role="status">{state.ok && <IconCheck size={14} />} {state.msg}</div>}
    </div>
  )
}

// ---------------------------------------------------------------- settings

export function GameSourcesSettings() {
  const [sources, setSources] = useState<GameSource[] | null>(null)
  const [status, setStatus] = useState<GameMetaStatus | null>(null)
  const [open, setOpen] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const load = () => api.get<{ sources: GameSource[] }>('/modules/wittyplay/gamemeta/sources').then((r) => { setSources(r.sources); setFailed(false) }).catch((e) => { toast(e.message); setFailed(true) })
  useEffect(() => { load(); api.get<GameMetaStatus>('/modules/wittyplay/gamemeta/status').then(setStatus).catch(() => {}) }, [])
  const store = async (list: GameSource[]) => {
    setSources(list)
    try {
      const r = await api.put<{ sources: GameSource[] }>('/modules/wittyplay/gamemeta/sources', { sources: list.map((s) => ({ id: s.id, on: s.on })) })
      setSources(r.sources)
    } catch (e: any) { toast(e.message); load() }
  }
  const move = (i: number, d: number) => { const l = [...sources!]; const [x] = l.splice(i, 1); l.splice(i + d, 0, x); store(l) }
  const refetch = async () => {
    if (!await ask({ title: 'Look up every game again?', body: 'This forgets what every source said about every game, and asks again. Games you locked stay as they are.', confirm: 'Look up all again' })) return
    try { await api.post('/modules/wittyplay/gamemeta/refetch'); toast('Looking up every game again') } catch (e: any) { toast(e.message) }
  }
  const consoles = status ? Object.entries(status.consoles).filter(([, c]) => c.total > 0).sort((a, b) => b[1].total - a[1].total) : []
  return (
    <Section id="games" title="Video games" desc="Sources run in the background, batched and at each source's own pace. Your game files never leave this server: only their names, checksums or sizes are looked up, as each source says below. Higher in the list is believed first."
      actions={<button className="btn sm ghost" onClick={refetch}><IconRefresh /> Look up all again</button>}>
      {sources === null ? (failed ? <LoadError what="The sources" onRetry={() => { setFailed(false); void load() }} /> : <Spinner />) : sources.length === 0 ? <p className="muted">There are no sources to choose from.</p> : (
        <ol className="gm-sources">
          {sources.map((s, i) => {
            const needsKey = s.fields.length > 0
            const shown = open === s.id
            return (
              <li key={s.id} className={'gm-source' + (s.on ? '' : ' off')}>
                <div className="gm-source-text">
                  <div className="gm-source-head"><b>{s.name}</b><span className="pill">{!needsKey ? 'No API key needed' : s.ready ? 'Key saved' : 'Needs a key'}</span><span className="muted">{s.cost}</span></div>
                  <p>{s.why}</p>
                  {s.unavailable && <div className="set-note bad">{s.unavailable}</div>}
                  <details>
                    <summary>What it sends and its limits</summary>
                    <dl>
                      <dt>Sends</dt><dd>{s.sends}.</dd>
                      <dt>Limit</dt><dd>{s.limit}{s.allowance ? ` Used ${(s.used || 0).toLocaleString()} of ${s.allowance.toLocaleString()} ${s.period === 'day' ? 'today' : `this ${s.period}`}.` : ''}</dd>
                      <dt>Licence</dt><dd>{s.license}.</dd>
                      <dt>Gives</dt><dd>{s.gives.join(', ')}.</dd>
                    </dl>
                    <WebLink href={s.site}>{s.name} website</WebLink>
                  </details>
                </div>
                <div className="gm-source-actions">
                  {needsKey && <button className="btn sm" aria-expanded={shown} onClick={() => setOpen(shown ? null : s.id)}>{s.ready ? 'Change key' : 'Add a key'}</button>}
                  <button className="btn sm ghost square" disabled={i === 0} onClick={() => move(i, -1)} aria-label={`Believe ${s.name} sooner`} title="Sooner"><IconUp /></button>
                  <button className="btn sm ghost square" disabled={i === sources.length - 1} onClick={() => move(i, 1)} aria-label={`Believe ${s.name} later`} title="Later"><IconDown /></button>
                  <Switch label={`${s.name} on`} checked={s.on} onChange={(v) => store(sources.map((x) => (x.id === s.id ? { ...x, on: v } : x)))} />
                </div>
                {shown && (
                  <div className="gm-source-key">
                    <GameKeyFields source={s} />
                  </div>
                )}
              </li>
            )
          })}
        </ol>
      )}
      {status && status.total > 0 && (
        <Row label="How it's going" desc={status.pending > 0 ? `${status.pending.toLocaleString()} still to look up.` : status.pictures > 0 ? `${status.pictures.toLocaleString()} still to fetch pictures for.` : 'Finished for now.'} stack>
          <table className="gm-tally">
            <thead><tr><th scope="col">Console</th><th scope="col">Games</th><th scope="col">Matched</th><th scope="col">By exact file</th></tr></thead>
            <tbody>
              {consoles.map(([id, c]) => <tr key={id}><td>{id.toUpperCase()}</td><td>{c.total.toLocaleString()}</td><td>{c.matched.toLocaleString()}</td><td>{c.byChecksum.toLocaleString()}</td></tr>)}
            </tbody>
          </table>
        </Row>
      )}
    </Section>
  )
}
