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
import { Btn, count, Empty, Go, Head, M, Pick, stateOf, useAsk, useWorld, Wait } from '../kit'
import { Fix } from './Consoles'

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
      <div className="w-tools w-tabs"><Pick label="Part" hidden value={tab} options={[{ value: 'consoles', label: 'Consoles' }, { value: 'bios', label: 'BIOS files' }, { value: 'streaming', label: 'Streaming, limits' }]} onChange={setTab} /></div>
      {tab === 'consoles' ? <Cores retry={retry} /> : tab === 'bios' ? <Bios /> : <Streaming />}
    </>
  )
}

function Cores({ retry }: { retry: () => void }) {
  const w = useWorld()
  const [all, setAll] = useState(false)
  const [picking, setPicking] = useState<GameConsole | null>(null)
  const { data } = useAsk<GameConsole[]>('/games/consoles')
  const list = data ?? w.consoles
  const rank = (c: GameConsole) => (c.totalGames ? 0 : 2) + (stateOf(c).tone === 'ok' ? 1 : 0)
  const shown = [...list].filter((c) => all || c.totalGames).sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name))
  const again = () => { retry(); w.section({ at: 'settings' }); w.go({ at: 'admin' }) }
  return (
    <>
      <div className="w-cores">{shown.map((c, i) => { const s = stateOf(c); return (
        <section key={c.id} className="w-panel w-core" style={colours(c.id)} data-block><ConsoleArt c={c} />
          <div><h2>{c.name}</h2><p className="w-soft">{[count(c.totalGames ?? 0, 'game'), s.tone === 'ok' && c.playsOn ? `plays with ${c.installed.find((k) => k.id === c.playsOn)?.name ?? c.playsOn}` : ''].filter(Boolean).join(' · ')}</p>{s.tone === 'ok' && <span className="w-state ok"><Icon name="check" />Ready</span>}</div>
          {!!c.cores.length && <Btn kind="soft" first={i === 0} id={'core' + c.id} onClick={() => setPicking(c)}>Choose the core</Btn>}
          {s.tone !== 'ok' && <Fix c={c} onFixed={again} />}
        </section>) })}</div>
      {!all && list.some((c) => !c.totalGames) && <div className="w-acts w-mid"><Btn icon="plus" id="all-consoles" onClick={() => setAll(true)}>{`Show ${list.filter((c) => !c.totalGames).length} consoles without games`}</Btn></div>}
      {!w.app && <div className="w-panel w-narrow w-gos"><Go icon="chip" title="Cores of your own" text="Add one that isn’t in the list" onClick={page('wittyplay-custom')} /><Go icon="consoles" title="Separate emulators" text="For consoles no core plays" onClick={page('wittyplay-emulators')} /></div>}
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
