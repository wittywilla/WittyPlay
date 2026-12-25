// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// One game: play it or go on from any save, who is playing, what the buttons do; everything rarer is under More.
import { lazy, Suspense, useEffect, useMemo, useState, type ReactNode } from 'react'
import { api } from '../../api'
import { useBinaryUrl } from '../../pictures'
import { ask as askFirst, Sheet } from '../../host/ui/Overlay'
import { useSettingsHost } from '../../pages/games/consoles'
import { artFor, ART_H, ART_W } from '../../../art'
import { CheatsPanel, PatchesPanel, SettingsPanel, type LevelChoice } from '../../../Panels'
import { loadSchema, useSettings, type Level, type Schema } from '../../../settings'
import { describeKey, type KeyMap } from '../../../mapping'
import type { ControlsData } from '../../../consoles'
import { PadGlyph, useInputKind, type PromptButton } from '../../../prompts'
import { familyOf } from '../../../words'
import { saveTitle, statesOf } from '../../../saves'
import { ConsoleArt, Shell } from '../art'
import GameFile from '../GameFile'
import { Icon } from '../icons'
import { Btn, count, Empty, Failed, forget, Go, M, nameOf, Pick, stateOf, useAsk, usePicture, useWorld, Wait, when, type Game, type SaveSlot } from '../kit'
import { Fix } from './Consoles'

const CorePicker = lazy(() => import('../../pages/games/CorePicker'))
type Check = { ready: boolean; reason?: string; message?: string; notice?: string; core?: { id: string; name: string }; alternative?: { id: string; name: string } }
type Meta = { players?: number; developer?: string; publisher?: string; released?: string; franchise?: string; matchSource?: string }
type Versions = { versions: { id: number; label: string; current?: boolean }[] }
type Kept = { favourite: boolean; note: string; plays: number; lastPlayed: number; seconds?: number }
type Achievements = { state: string; message?: string; achievements: { id: number; title: string; description: string; points: number; badge?: string }[] }

export const spent = (s: number) => (s < 60 ? '' : s < 3600 ? `${Math.round(s / 60)} min played` : `${(s / 3600).toFixed(s < 36000 ? 1 : 0)} h played`)

function Save({ g, s, first }: { g: Game; s: SaveSlot; first?: boolean }) {
  const w = useWorld()
  const thumb = useBinaryUrl(s.hasThumb ? `${M}/games/${g.id}/saves/${s.slot}/thumb` : null, s.updatedAt)
  return (
    <button type="button" className="w-save" data-first={first || undefined} data-key={`save${s.slot}`} onClick={() => w.play({ item: g.id, slot: s.slot })}>
      <span className="w-save-screen">{thumb ? <img src={thumb} alt="" /> : <Icon name="save" />}<i><Icon name="play" /></i></span>
      <b dir="auto">{saveTitle(s)}</b><small>{when(s.updatedAt)}</small>
    </button>
  )
}

/** The controllers in the room, in the order the game takes them. */
export function Players({ most }: { most: number }) {
  const [pads, setPads] = useState<{ index: number; id: string }[]>([])
  useEffect(() => {
    const see = () => { try { setPads([...navigator.getGamepads()].filter((p): p is Gamepad => !!p?.connected).map((p) => ({ index: p.index, id: p.id }))) } catch { setPads([]) } }
    see()
    window.addEventListener('gamepadconnected', see); window.addEventListener('gamepaddisconnected', see)
    return () => { window.removeEventListener('gamepadconnected', see); window.removeEventListener('gamepaddisconnected', see) }
  }, [])
  const touch = navigator.maxTouchPoints > 0
  const remote = useInputKind().kind === 'remote'
  const alone = pads.length === 0
  return (
    <ul className="w-players">
      {Array.from({ length: Math.max(1, Math.min(4, most)) }, (_, n) => {
        const p = pads[n]
        const name = p ? p.id.replace(/\s*\((?:STANDARD GAMEPAD|Vendor|.*Product).*$/i, '').replace(/^[0-9a-f]{4}-[0-9a-f]{4}-/i, '') || 'Controller' : n === 0 && alone ? (remote ? 'TV remote' : touch ? 'Touch buttons on the screen' : 'Keyboard') : 'Press a button on a controller to join'
        return <li key={n} className={p || (n === 0 && alone) ? 'on' : ''}><b>P{n + 1}</b><Icon name={p || (n === 0 && alone && remote) ? 'consoles' : n === 0 && alone && !touch ? 'keyboard' : n === 0 && alone ? 'consoles' : 'plus'} /><span>{name}</span></li>
      })}
    </ul>
  )
}

// Consoles with two buttons, and the kinds of game that wait for you: what a TV remote is enough for.
const FEW = ['nes', 'gb', 'gbc', 'sms', 'gg', 'ngp', 'ngpc', 'ws', 'wsc', 'pokemini', 'sg1000', 'atari2600']
/** On a television with no controller in the room: whether the remote will do, and what to do if not. */
function WithRemote({ console: c, genres }: { console: string; genres?: string[] }) {
  const input = useInputKind()
  if (input.kind !== 'remote') return null
  const calm = FEW.includes(c) && /puzzle|board|card|quiz|trivia|strategy|casino|education/i.test(String(genres))
  return <p className="w-note"><Icon name={calm ? 'check' : 'info'} />{calm
    ? 'Your remote can play this: the arrows move, OK is the main button, and Back opens the menu, with Start in it.'
    : 'This one is better with a controller. Your phone can be one: press Play, then Back, open Controllers for a code, and type it on your phone under Together.'}</p>
}

const PRESSES: Record<number, PromptButton> = { 0: 'confirm', 8: 'back', 1: 'west', 9: 'north', 10: 'lb', 11: 'rb', 12: 'lt', 13: 'rt', 2: 'select', 3: 'start' }
/** The console's own controller, and what presses each of its buttons on what is in hand. */
function HowTo({ console: c }: { console: string }) {
  const { data } = useAsk<ControlsData>(`/consoles/${encodeURIComponent(c)}/controls?device=desktop`)
  const input = useInputKind()
  const pad = useMemo(() => { try { return [...navigator.getGamepads()].find((p) => p?.connected) } catch { return undefined } }, [input.kind])
  if (!data) return null
  const art = artFor(data.pad.art)
  const label = new Map(data.targets.map((t) => [t.id, t.label]))
  const family = pad ? familyOf(pad.id) : input.family
  const keys: KeyMap = data.saved.keyboard ?? data.defaults.keyboard
  const buttons = data.targets.filter((t) => t.group !== 'dpad' && t.group !== 'stick' && PRESSES[t.id])
  // A pad's own letters differ from the console's, so its bottom button is shown as that pad prints it.
  const swap = family === 'nintendo'
  const glyph = (id: number) => { const b = PRESSES[id]; return swap && b === 'confirm' ? 'back' : swap && b === 'back' ? 'confirm' : swap && b === 'west' ? 'west' : b }
  if (!pad && input.kind !== 'remote' && window.matchMedia('(pointer: coarse)').matches) return <p className="w-soft">Press Play and the console’s buttons appear on this screen: {['Move', ...buttons.map((t) => t.label)].join(', ')}. The menu button at the top saves and quits.</p>
  return (
    <div className="w-howto">
      <svg viewBox={`0 0 ${ART_W} ${ART_H}`} aria-hidden="true">
        <path className="body" d={art.body} />
        {art.wells?.map((x, i) => <circle key={i} className="well" cx={x.x} cy={x.y} r={x.r + 12} />)}
        {art.slots.filter((s) => label.has(s.t)).map((s) => s.shape === 'round' ? <g key={s.t}><circle className="key" cx={s.x} cy={s.y} r={s.w / 2 - 3} /><text x={s.x} y={s.y}>{label.get(s.t)!.length < 3 ? label.get(s.t) : ''}</text></g>
          : <rect key={s.t} className={s.shape === 'stick' ? 'nub' : 'key'} x={s.x - s.w / 2} y={s.y - s.h / 2} width={s.w} height={s.h} rx={s.shape === 'pill' ? s.h / 2 : s.shape === 'stick' ? s.w / 2 : 6} />)}
      </svg>
      <ul>
        <li><b>Move</b><span>{pad ? <PadGlyph button="dpad" family={family} /> : <kbd>Arrows</kbd>}</span></li>
        {buttons.map((t) => <li key={t.id}><b>{t.label}</b><span>{pad ? <PadGlyph button={glyph(t.id)} family={family} /> : <kbd>{describeKey(keys[t.id])}</kbd>}</span></li>)}
        <li><b>Menu</b><span>{pad ? <><PadGlyph button="select" family={family} /><PadGlyph button="start" family={family} /></> : <kbd>Esc</kbd>}</span></li>
      </ul>
    </div>
  )
}

function Options({ g, short }: { g: Game; short: string }) {
  const w = useWorld()
  const host = useSettingsHost(w.admin)
  const [schema, setSchema] = useState<Schema | null>(null)
  const [level, setLevel] = useState<Level>('game')
  const [group, setGroup] = useState('display')
  useEffect(() => { loadSchema(host).then(setSchema, (e) => w.say(e?.message || 'The options didn’t arrive')) }, [host]) // eslint-disable-line react-hooks/exhaustive-deps
  const s = useSettings(host, useMemo(() => ({ item: g.id }), [g.id]), w.say)
  if (!schema || !s.view) return <Wait />
  const levels: LevelChoice[] = [{ level: 'game', label: 'This game' }, { level: 'console', label: `All ${short} games` }, { level: 'person', label: 'All my games' }]
  const names: Record<string, string> = { display: 'Picture', audio: 'Sound', emulation: 'Speed', states: 'Saves', controller: 'Controller', hotkeys: 'Shortcuts', osd: 'Numbers' }
  const groups = [...new Set(schema.settings.map((d) => d.group))].filter((x) => names[x])
  return <><Pick label="Which options" hidden value={group} options={groups.map((x) => ({ value: x, label: names[x] }))} onChange={setGroup} /><SettingsPanel schema={schema} api={s} view={s.view} groups={[group]} level={level} levels={levels} onLevel={setLevel} consoleName={short} host={host} say={w.say} presets={group === 'display' ? [...schema.presets, ...s.view.resolved.presets] : undefined} /></>
}

function Trophies({ id }: { id: number }) {
  const { data, error, retry } = useAsk<Achievements>(`/items/${id}/achievements`)
  if (error) return <Failed what="The achievements" why={error} retry={retry} />
  if (!data) return <Wait />
  if (!data.achievements.length) return <Empty art={<Icon name="trophy" />} title="No achievements to show" text={data.message || 'None are known for this game.'} />
  return <ul className="w-trophies">{data.achievements.map((a) => <li key={a.id}><Icon name="trophy" /><span><b>{a.title}</b><small>{a.description}</small></span><em>{a.points}</em></li>)}</ul>
}

type Open = 'saves' | 'cheats' | 'patches' | 'options' | 'trophies' | 'versions' | 'core' | 'file' | null

export function GameDetail({ id }: { id: number }) {
  const w = useWorld()
  const game = useAsk<Game>(`/games/${id}`)
  const check = useAsk<Check>(`/games/${id}/check`)
  const saves = useAsk<SaveSlot[]>(`/games/${id}/saves`)
  const meta = useAsk<Meta>(`/games/${id}/metadata`)
  const mine = useAsk<Kept>(`/games/${id}/meta`)
  const versions = useAsk<Versions>(`/games/${id}/versions`)
  // "When a game is opened", as this person set it for this console and game.
  const opening = useAsk<{ resolved?: { values?: Record<string, unknown> } }>(`/games/settings?console=${encodeURIComponent(game.data?.console ?? '')}&item=${id}`)
  const fresh = opening.data?.resolved?.values?.['states.resume'] === 'never'
  const host = useSettingsHost(w.admin)
  const [open, setOpen] = useState<Open>(null)
  const [cover] = usePicture(id, 'poster', 640)
  const [wide] = usePicture(game.data?.backdrop ? id : undefined, 'backdrop', 1280)
  const newest = statesOf(saves.data ?? []).sort((a, b) => b.updatedAt - a.updatedAt).find((s) => s.hasThumb)
  const thumb = useBinaryUrl(newest ? `${M}/games/${id}/saves/${newest.slot}/thumb` : null, newest?.updatedAt)
  const g = game.data
  useEffect(() => { w.ambient(id, g?.console) }, [id, g?.console]) // eslint-disable-line react-hooks/exhaustive-deps
  if (game.error) return <Failed what="This game" why={game.error} retry={game.retry} />
  if (!g) return <Wait what="Opening the game" />
  const c = w.consoleOf(g.console)
  const all = [...(saves.data ?? [])].sort((a, b) => b.updatedAt - a.updatedAt)
  const list = statesOf(all)
  const st = c && stateOf(c)
  const stop = check.data && !check.data.ready
  const kept = mine.data
  const favourite = kept?.favourite ?? g.favourite
  const heart = async () => {
    const next = !favourite
    mine.set({ ...(kept ?? { note: '', plays: 0, lastPlayed: 0 }), favourite: next })
    try { await api.put(`${M}/games/${id}/meta`, { favourite: next }); forget('/games/home'); forget('/games?') } catch { mine.retry(); w.say('That could not be kept. Try again.') }
  }
  const facts = [c && nameOf(c), g.year, g.genres?.slice(0, 2).join(', '), meta.data?.players ? (meta.data.players > 1 ? `1 to ${meta.data.players} players` : '1 player') : ''].filter(Boolean)
  const about: [string, ReactNode][] = ([['Made by', meta.data?.developer || g.studio], ['Published by', meta.data?.publisher !== meta.data?.developer ? meta.data?.publisher : ''], ['Series', meta.data?.franchise], ['Details and pictures from', meta.data?.matchSource && meta.data.matchSource !== 'manual' ? meta.data.matchSource : ''], ['Rated', g.contentRating], ['Plays with', check.data?.core?.name]] as [string, string | undefined][]).filter(([, v]) => v) as [string, ReactNode][]
  const more: { id: Exclude<Open, null>; icon: string; title: string; text: string; show?: boolean }[] = [
    { id: 'versions', icon: 'copy', title: 'Versions', text: count(versions.data?.versions.length ?? 0, 'version'), show: (versions.data?.versions.length ?? 0) > 1 },
    { id: 'options', icon: 'settings', title: 'How it plays', text: 'Picture, sound, speed, shortcuts' },
    { id: 'trophies', icon: 'trophy', title: 'Achievements', text: 'What there is to earn' },
    { id: 'cheats', icon: 'code', title: 'Cheats', text: 'Your own codes' },
    { id: 'patches', icon: 'patch', title: 'Patches', text: 'Translations and fixes of your own' },
    { id: 'file', icon: 'save', title: 'Your game file', text: 'Keep or move your saves and settings' },
    { id: 'core', icon: 'chip', title: 'Which core plays it', text: check.data?.core?.name ?? 'Choose one', show: w.admin },
  ]
  const titles: Record<Exclude<Open, null>, string> = { saves: 'Your saves', cheats: 'Cheats', patches: 'Patches', options: 'How it plays', trophies: 'Achievements', versions: 'Versions', file: 'Your game file', core: '' }
  return (
    <>
      <section className="w-game" data-block>
        <div className="w-game-cover"><Shell console={g.console || ''} media={c?.media} style={w.look.pictures} mark={g.title} src={cover} short={c?.short ?? ''} tilt /></div>
        <div className="w-game-words">
          <h1 dir="auto">{g.title}</h1>
          <p className="w-hero-line">{facts.join(' · ')}</p>
          {(!!kept?.lastPlayed || !!g.rating) && <p className="w-game-stats">{!!kept?.lastPlayed && <span><Icon name="clock" />{[`Played ${when(kept.lastPlayed)}`, spent(kept.seconds ?? 0), kept.plays > 1 ? count(kept.plays, 'time') : ''].filter(Boolean).join(' · ')}</span>}{!!g.rating && <span><b>{g.rating.toFixed(1)}</b> of 10</span>}</p>}
          {stop && (c && st && st.tone !== 'ok' ? <Fix c={c} first onFixed={() => { check.retry(); w.go({ ...w.place }) }} /> : <section className="w-fix"><Icon name="warn" /><div><b>It can’t be played yet</b><p>{check.data?.message || 'The server did not say what is missing.'}</p></div></section>)}
          {!stop && <WithRemote console={g.console || ''} genres={g.genres} />}
          {!stop && check.data?.notice && <p className="w-note"><Icon name="info" />{check.data.notice}</p>}
          {!stop && c?.speed && <p className="w-note"><Icon name={c.speed.verdict === 'may-be-slow' ? 'warn' : 'info'} /><span><b>{c.speed.title}.</b> {c.speed.text}</span></p>}
          <div className="w-acts">
            {!stop && <Btn kind="main" big icon="play" id="play" first onClick={() => w.play({ item: id, resume: !fresh })}>{list.length && !fresh ? 'Continue' : 'Play'}</Btn>}
            {!!list.length && !stop && <Btn big id="fresh" onClick={() => w.play({ item: id, resume: fresh })}>{fresh ? 'Continue' : 'From the start'}</Btn>}
            <Btn big icon={favourite ? 'heart-on' : 'heart'} id="heart" label={favourite ? 'Take out of your favorites' : 'Add to your favorites'} pressed={!!favourite} onClick={() => void heart()} />
          </div>
          {g.overview && <p className="w-game-about" dir="auto">{g.overview}</p>}
        </div>
        {thumb ? <div className="w-hero-screen"><span><img src={thumb} alt="The moment you stopped at" /></span></div> : wide ? <img className="w-game-wide" src={wide} alt="" /> : c && <div className="w-game-machine"><ConsoleArt c={c} /></div>}
      </section>
      <div className="w-two">
        <section className="w-panel" data-block><header><h2>Your saves</h2>{!!all.length && <Btn kind="quiet" id="saves-more" onClick={() => setOpen('saves')}>Manage</Btn>}</header>
          {list.length ? <div className="w-saves">{list.slice(0, 6).map((s) => <Save key={s.slot} g={g} s={s} />)}</div> : <p className="w-soft">Your place is kept when you leave the game. It shows here with a picture, and you can go on from it.</p>}
        </section>
        <section className="w-panel" data-block><header><h2>Who is playing</h2></header><Players most={meta.data?.players || c?.capabilities?.input.ports || 1} /></section>
        <section className="w-panel" data-block><header><h2>How to play</h2><Btn kind="quiet" id="buttons" onClick={() => w.go({ at: 'settings', q: 'controllers', console: g.console })}>Change</Btn></header>{g.console && <HowTo console={g.console} />}</section>
        <section className="w-panel" data-block><header><h2>More</h2></header><div className="w-gos">{more.filter((m) => m.show !== false).map((m) => <Go key={m.id} icon={m.icon} title={m.title} text={m.text} onClick={() => setOpen(m.id)} />)}</div>{!!about.length && <dl className="w-facts">{about.map(([k, v]) => <div key={k}><dt>{k}</dt><dd dir="auto">{v}</dd></div>)}</dl>}</section>
      </div>
      {open && open !== 'core' && (
        <Sheet title={titles[open]} onClose={() => { setOpen(null); if (open === 'saves') saves.retry() }} className="w-sheet">
          {open === 'saves' && <ManageSaves g={g} list={all} changed={() => { saves.retry(); forget('/games/home') }} />}
          {open === 'cheats' && <CheatsPanel host={host} itemId={id} title={g.title} say={w.say} />}
          {open === 'patches' && <PatchesPanel host={host} itemId={id} say={w.say} />}
          {open === 'options' && <Options g={g} short={c?.short ?? ''} />}
          {open === 'trophies' && <Trophies id={id} />}
          {open === 'file' && <GameFile host={host} itemId={id} title={g.title} say={w.say} changed={() => { saves.retry(); mine.retry(); forget('/games/home') }} />}
          {open === 'versions' && <div className="w-gos">{versions.data?.versions.map((v) => <Go key={v.id} icon={v.id === id ? 'check' : 'copy'} title={v.label || g.title} text={v.id === id ? 'This one' : v.current ? 'The one shown in your library' : undefined} onClick={() => { setOpen(null); if (v.id !== id) w.go({ at: 'game', item: v.id, title: v.label }) }} />)}</div>}
        </Sheet>
      )}
      {open === 'core' && <Suspense fallback={null}><CorePicker scope={{ kind: 'game', itemId: id, title: g.title, consoleShort: c?.short ?? '' }} onClose={() => { setOpen(null); check.retry() }} /></Suspense>}
    </>
  )
}

function ManageSaves({ g, list, changed }: { g: Game; list: SaveSlot[]; changed: () => void }) {
  const w = useWorld()
  const [naming, setNaming] = useState<number | null>(null)
  const [name, setName] = useState('')
  if (!list.length) return <Empty art={<Icon name="save" />} title="No saves left" text="Your place is kept again when you next leave the game." />
  const rename = async (s: SaveSlot) => { try { await api.patch(`${M}/games/${g.id}/saves/${s.slot}`, { name: name.trim() }); setNaming(null); changed() } catch (e) { w.say(e instanceof Error ? e.message : 'The name could not be kept.') } }
  const remove = async (s: SaveSlot) => {
    if (!await askFirst({ title: `Delete “${saveTitle(s)}”?`, body: 'This save is gone for good. The others stay.', confirm: 'Delete', danger: true })) return
    try { await api.del(`${M}/games/${g.id}/saves/${s.slot}`); changed() } catch { w.say('It could not be deleted. Try again.') }
  }
  const useIt = async (s: SaveSlot) => {
    try { await api.post(`${M}/games/${g.id}/saves/${s.slot}/use`, {}); changed(); w.say('The game uses that save now. The one it replaced is in the list.') } catch (e) { w.say(e instanceof Error ? e.message : 'That save could not be used. Try again.') }
  }
  return (
    <ul className="w-manage">{list.map((s) => (
      <li key={s.slot}>{naming === s.slot
        ? <form onSubmit={(e) => { e.preventDefault(); void rename(s) }}><input autoFocus maxLength={80} value={name} aria-label="Name of this save" onChange={(e) => setName(e.target.value)} /><Btn kind="main" onClick={() => void rename(s)}>Keep</Btn><Btn kind="quiet" onClick={() => setNaming(null)}>Cancel</Btn></form>
        : <><span><b dir="auto">{saveTitle(s)}</b><small>{when(s.updatedAt)}</small></span>{s.kind === 'battery' ? <Btn kind="quiet" onClick={() => void useIt(s)}>Use this one</Btn> : s.slot > 0 && s.slot < 100 && <Btn kind="quiet" onClick={() => { setName(s.name ?? ''); setNaming(s.slot) }}>Rename</Btn>}<Btn kind="quiet" icon="trash" label={`Delete ${saveTitle(s)}`} onClick={() => void remove(s)} /></>}</li>))}</ul>
  )
}
