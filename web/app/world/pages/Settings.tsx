// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What a person can change for themselves, a few plain doors; and the administrator's one apart, at the end.
import { useEffect, useMemo, useState } from 'react'
import { api } from '../../api'
import { MappingScreen } from '../../pages/Games'
import { useSettingsHost } from '../../pages/games/consoles'
import { SettingsPanel } from '../../../Panels'
import { loadSchema, useSettings, type Schema } from '../../../settings'
import { PromptBar } from '../../../prompts'
import { ConsoleArt } from '../art'
import { Icon } from '../icons'
import { Btn, Go, Head, M, OnOff, Pick, useAsk, useWorld, Wait } from '../kit'
import { StarterGames } from '../starter'

export function Settings() {
  const w = useWorld()
  const q = w.place.q
  if (q === 'controllers') return <div className="w-studio"><MappingScreen initial={w.place.console} onClose={w.back} /></div>
  if (q === 'play') return <HowPlay />
  if (q === 'friends') return <Friends />
  return (
    <>
      <Head title="Settings" sub="For you. Nobody else’s games change." />
      <div className="w-two w-settings">
        <section className="w-panel"><header><h2>Yours</h2></header><div className="w-gos">
          <Go first icon="look" title="How it looks" text="Themes, pictures, sizes and letters" onClick={() => w.go({ at: 'look' })} />
          <Go icon="consoles" title="Controllers" text="Test one, and choose what its buttons do" onClick={() => w.go({ at: 'settings', q: 'controllers', title: 'Controllers' })} />
          <Go icon="wave" title="How games play" text="Picture, sound, speed and saves" onClick={() => w.go({ at: 'settings', q: 'play', title: 'How games play' })} />
          <Go icon="shield" title="What friends see" text="Whether you are here, and what you play" onClick={() => w.go({ at: 'settings', q: 'friends', title: 'What friends see' })} />
        </div></section>
        <section className="w-panel"><header><h2>Help</h2></header><div className="w-gos">
          <Go icon="help" title="How to get around" text="With a controller, a remote, keys or a finger" onClick={() => w.go({ at: 'help' })} />
        </div>
          <p className="w-soft w-legal">Add only games you own or that are free to share. WittyPlay comes with no games, BIOS files or keys. Console names belong to their owners and are used only to say what a game runs on.</p>
          {w.admin && <><header><h2>For the administrator</h2></header><div className="w-gos"><Go icon="key" title="Games on this server" text="Consoles and cores, BIOS files, streaming, limits" onClick={() => w.go({ at: 'admin' })} /></div><div className="w-acts"><StarterGames added={false} quiet /></div></>}
        </section>
      </div>
    </>
  )
}

function HowPlay() {
  const w = useWorld()
  const host = useSettingsHost(w.admin)
  const [schema, setSchema] = useState<Schema | null>(null)
  const [group, setGroup] = useState('display')
  const s = useSettings(host, useMemo(() => ({}), []), w.say)
  useEffect(() => { loadSchema(host).then(setSchema, (e) => w.say(e?.message || 'The options didn’t arrive')) }, [host]) // eslint-disable-line react-hooks/exhaustive-deps
  const names: Record<string, string> = { display: 'Picture', audio: 'Sound', emulation: 'Speed', states: 'Saves', controller: 'Controller', hotkeys: 'Shortcuts', osd: 'Numbers' }
  return (
    <>
      <Head title="How games play" sub="For all your games. One game can have its own, on its page." />
      {!schema || !s.view ? <Wait /> : <section className="w-panel w-narrow"><Pick label="Which options" hidden value={group} options={[...new Set(schema.settings.map((d) => d.group))].filter((g) => names[g]).map((g) => ({ value: g, label: names[g] }))} onChange={setGroup} />
        <SettingsPanel schema={schema} api={s} view={s.view} groups={[group]} level="person" levels={[]} onLevel={() => {}} consoleName="" host={host} say={w.say} presets={group === 'display' ? schema.presets : undefined} /></section>}
    </>
  )
}

function Friends() {
  const w = useWorld()
  const me = useAsk<{ sharePlaying: boolean; appearOnline: boolean; canShare: boolean }>('/games/online/me')
  const change = async (v: Partial<{ sharePlaying: boolean; appearOnline: boolean }>) => { const old = me.data!; me.set({ ...old, ...v }); try { me.set({ ...old, ...(await api.put<object>(`${M}/games/online/me`, { sharePlaying: old.sharePlaying, appearOnline: old.appearOnline, ...v })) }) } catch { me.set(old); w.say('That could not be kept. Try again.') } }
  return (
    <>
      <Head title="What friends see" />
      {!me.data ? <Wait /> : <section className="w-panel w-narrow">
        <OnOff label="Friends see that I am here" on={me.data.appearOnline} disabled={!me.data.canShare} onChange={(appearOnline) => void change({ appearOnline })} />
        <OnOff label="Friends see what I play" help="Off shows you as here only" on={me.data.sharePlaying} disabled={!me.data.canShare || !me.data.appearOnline} onChange={(sharePlaying) => void change({ sharePlaying })} />
        {!me.data.canShare && <p className="w-soft">This profile has no friends to share with.</p>}</section>}
    </>
  )
}

export function Help() {
  const w = useWorld()
  const ways: [string, string, [string, string][]][] = [
    ['consoles', 'Controller', [['Stick or arrows', 'move'], ['Bottom button', 'choose'], ['Right button', 'back'], ['Shoulder buttons', 'next section'], ['Top button', 'search'], ['Start and Select together', 'the menu, in a game']]],
    ['home', 'Remote', [['Arrows', 'move'], ['OK', 'choose'], ['Back', 'back, and the menu in a game']]],
    ['keyboard', 'Keyboard', [['Arrow keys', 'move'], ['Enter', 'choose'], ['Esc', 'back, and the menu in a game'], ['/', 'search']]],
    ['look', 'Finger or mouse', [['Press a picture', 'open it'], ['Swipe a row', 'see more'], ['Corner button', 'the menu, in a game']]],
  ]
  return (
    <>
      <Head title="How to get around" sub={<>The way back to {w.server || 'the server'} is always at the top, in the corner.</>}><Btn first icon="consoles" id="test" onClick={() => w.go({ at: 'settings', q: 'controllers', title: 'Controllers' })}>Test a controller</Btn></Head>
      <div className="w-two">{ways.map(([icon, name, list]) => <section key={name} className="w-panel" data-block><header><h2><Icon name={icon} />{name}</h2></header><dl className="w-facts">{list.map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl></section>)}</div>
      <div className="w-end" aria-hidden="true"><ConsoleArt c={{ id: 'gba', media: 'pocket' }} /></div>
      <PromptBar items={[{ button: 'back', label: 'Back' }]} />
    </>
  )
}
