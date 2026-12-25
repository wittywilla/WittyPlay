// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The administrator's part, apart from the games: what each console needs, the BIOS files, streaming and limits.
import { Suspense, lazy, useState } from 'react'
import { host } from '../../bridge'
import { api } from '../../api'
import { getConsoles } from '../../pages/games/consoles'
import type { GameConsole } from '../../gameTypes'
import { ConsoleArt, colours } from '../art'
import { Icon } from '../icons'
import { Btn, count, Empty, forget, Go, Head, M, Pick, signOf, stateOf, useAsk, useWorld, Wait } from '../kit'
import { agree, Fix, offerOf } from './Consoles'
import { usePcGames } from '../pc'
import { StarterGames } from '../starter'

const CorePicker = lazy(() => import('../../pages/games/CorePicker'))
type Tab = 'consoles' | 'bios' | 'streaming'
type Knobs = Record<string, string>
const page = (id: string) => () => { void host().navigate({ page: id }).catch(() => {}) }

export function Admin({ retry }: { retry: () => void }) {
  const w = useWorld()
  const [tab, setTab] = useState<Tab>((w.place.q as Tab) || 'consoles')
  if (!w.admin) return <Empty title="Only for the administrator" text="The person who looks after this server can change what is here."><Btn kind="main" first onClick={w.back}>Back</Btn></Empty>
  return (
    <>
      <Head title="Games on this server" sub="For everyone who plays here" />
      <div className="w-tools w-tabs"><Pick label="Part" hidden value={tab} options={[{ value: 'consoles', label: 'Consoles' }, { value: 'bios', label: 'BIOS files' }, { value: 'streaming', label: 'Limits' }]} onChange={setTab} /></div>
      {tab === 'consoles' ? <Cores retry={retry} /> : tab === 'bios' ? <Bios /> : <Streaming />}
      <div className="w-acts"><StarterGames added /></div>
    </>
  )
}

function Cores({ retry }: { retry: () => void }) {
  const w = useWorld()
  const { have } = usePcGames()
  const [all, setAll] = useState(false)
  const [picking, setPicking] = useState<GameConsole | null>(null)
  const { data } = useAsk<GameConsole[]>('/games/consoles')
  const list = data ?? w.consoles
  const rank = (c: GameConsole) => (c.totalGames ? 0 : 2) + (stateOf(c).tone === 'ok' ? 1 : 0)
  const shown = [...list].filter((c) => all || c.totalGames).sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name))
  const needs = list.filter((c) => c.totalGames && stateOf(c).need === 'core' && offerOf(c))
  const [setting, setSetting] = useState('')
  const setUpAll = async () => {
    if (!(await agree([...new Map(needs.map((c) => [offerOf(c)!.id, offerOf(c)!])).values()]))) return
    const not: string[] = []
    for (const c of needs) { setSetting(c.name); try { await api.post(`${M}/gaming/cores/${offerOf(c)!.id}/install`) } catch { not.push(c.short) } }
    setSetting('')
    await getConsoles(true).catch(() => {})
    forget('/games/consoles')
    w.say(not.length ? `Not set up: ${not.join(', ')}. Try them one by one to see why.` : 'Every console is ready')
    again()
  }
  const again = () => { retry(); w.section({ at: 'settings' }); w.go({ at: 'admin' }) }
  return (
    <>
      {needs.length > 1 && <section className="w-fix" aria-live="polite"><Icon name="info" /><div><b>{`${needs.length} consoles need one small download each`}</b><p>{setting ? `Setting up ${setting}…` : 'The one recommended for each is taken from the libretro download server, once. Then its games play for everyone here.'}</p></div><Btn kind="main" id="set-all" icon="download" busy={!!setting} onClick={() => void setUpAll()}>{`Set up all ${needs.length}`}</Btn></section>}
      <div className="w-cores">{shown.map((c, i) => { const s = stateOf(c); return (
        <section key={c.id} className="w-panel w-core" style={colours(c.id)} data-block><ConsoleArt c={c} />
          <div><h2>{c.name}</h2><p className="w-soft">{[count(c.totalGames ?? 0, 'game'), s.tone === 'ok' && c.playsOn ? `plays with ${c.installed.find((k) => k.id === c.playsOn)?.name ?? c.playsOn}` : ''].filter(Boolean).join(' · ')}</p><span className={`w-state ${s.tone}`}><Icon name={signOf(s)} />{s.word}</span></div>
          {s.need === 'core' && <Fix c={c} onFixed={again} brief />}
          {!!c.cores.length && <Btn kind="soft" first={i === 0} id={'core' + c.id} onClick={() => setPicking(c)}>{s.tone === 'ok' ? 'Change' : 'Choose another'}</Btn>}
          {s.tone !== 'ok' && s.need !== 'core' && <Fix c={c} onFixed={again} />}
        </section>) })}</div>
      {!all && list.some((c) => !c.totalGames) && <div className="w-acts w-mid"><Btn icon="plus" id="all-consoles" onClick={() => setAll(true)}>{`Show ${list.filter((c) => !c.totalGames).length} consoles without games`}</Btn></div>}
      {!w.app && <div className="w-panel w-narrow w-gos"><Go icon="chip" title="Cores of your own" text="Add one that isn’t in the list" onClick={page('wittyplay-custom')} /><Go icon="consoles" title="Separate emulators" text="For consoles no core plays" onClick={page('wittyplay-emulators')} /></div>}
      {!w.app && have.length > 0 && <div className="w-panel w-narrow w-gos">{have.includes('shared') && <Go icon="consoles" title="Gaming PCs" text="Add, pair and wake the PCs everyone plays from" onClick={page('wittyrigs')} />}{have.includes('own') && <Go icon="settings" title="Game streaming" text="Who may add PCs of their own, and how they stream" onClick={page('wittycouch-settings')} />}</div>}
      {picking && <Suspense fallback={null}><CorePicker scope={{ kind: 'console', consoleId: picking.id, consoleShort: picking.short }} onClose={() => { setPicking(null); void getConsoles(true).then(again) }} /></Suspense>}
    </>
  )
}

function Bios() {
  const w = useWorld()
  const list = w.consoles.filter((c) => c.bios?.length).sort((a, b) => Number(!!b.totalGames) - Number(!!a.totalGames) || Number(b.bios!.some((f) => f.required)) - Number(a.bios!.some((f) => f.required)))
  return (
    <>
      <section className="w-fix"><Icon name="info" /><div><b>Files that come from a console itself</b><p>Some consoles need one to start their games. WittyPlay has none of them and downloads none: copy them from consoles of your own, into a folder named BIOS beside your games. They are found by themselves at the next look through the library.</p></div>{!w.app && <Btn kind="main" first icon="plus" id="bios-add" onClick={page('wittyplay-store')}>Add a file</Btn>}</section>
      <div className="w-cores">{list.map((c) => <section key={c.id} className="w-panel w-core" style={colours(c.id)} data-block><ConsoleArt c={c} /><div><h2>{c.name}</h2><ul className="w-files">{c.bios!.map((b) => <li key={b.file}><code>{b.file}</code><small>{b.for}{b.required ? '' : ' · not needed for most games'}</small></li>)}</ul></div><span className={`w-state ${c.biosMissing ? 'warn' : c.bios!.some((b) => b.required) && !c.ready ? 'off' : 'ok'}`}><Icon name={c.biosMissing ? 'warn' : c.bios!.some((b) => b.required) && !c.ready ? 'info' : 'check'} />{c.biosMissing ? 'Missing' : c.bios!.some((b) => b.required) ? (c.ready ? 'Found' : 'Needed') : 'Plays without'}</span></section>)}</div>
    </>
  )
}

const KNOBS: { key: string; title: string; text: string; options: [string, string][] }[] = [
  { key: 'gamingMaxSessions', title: 'Games at the same time', text: 'Each one uses about one part of the processor.', options: [['1', '1'], ['2', '2'], ['4', '4'], ['8', '8']] },
  { key: 'gamingMaxGpuSessions', title: 'Of those, drawn by the graphics card', text: 'The newer consoles, in three dimensions.', options: [['1', '1'], ['2', '2'], ['4', '4']] },
  { key: 'gamingQuality', title: 'Picture over the network', text: 'Automatic follows each connection.', options: [['', 'Automatic'], ['low', 'Light'], ['high', 'Sharp']] },
  { key: 'gamingMaxSpeed', title: 'Fast forward, at most', text: 'Faster uses more of the processor.', options: [['', 'Usual'], ['2', '2×'], ['4', '4×'], ['8', '8×']] },
]
function Streaming() {
  const w = useWorld()
  const { data, set } = useAsk<Knobs>('/gaming/settings')
  if (!data) return <Wait />
  const put = async (key: string, v: string) => { const old = data; set({ ...data, [key]: v }); try { set({ ...old, [key]: v, ...(await api.put<Knobs>(`${M}/gaming/settings`, { [key]: v })) }) } catch (e) { set(old); w.say(e instanceof Error && e.message ? e.message : 'That could not be kept.') } }
  return (
    <section className="w-panel w-narrow w-picks">
      {KNOBS.map((k) => <div key={k.key} className="w-knob"><div><b>{k.title}</b><small>{k.text}</small></div><Pick label={k.title} hidden value={data[k.key] ?? ''} options={(k.options.some(([v]) => v === (data[k.key] ?? '')) ? k.options : [...k.options, [data[k.key], data[k.key]] as [string, string]]).map(([value, label]) => ({ value, label }))} onChange={(v) => void put(k.key, v)} /></div>)}
      {!w.app && <div className="w-gos"><Go icon="settings" title="Everything else" text="Network, unpacking, graphics cards and fixes" onClick={page('wittyplay-settings')} /></div>}
    </section>
  )
}
