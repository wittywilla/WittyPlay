// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as RKeyboardEvent } from 'react'
import { reducedMotion } from './display'
import { ago } from './words'
import { ConfirmPanel } from './QuickMenu'
import { cleanSaveName, defaultSaveName, MAX_SAVE_NAME, replaceQuestion, saveNameFits, saveTitle, slotName as slotNameOf, statesOf, type SaveSlot } from './saves'
import { useBinaryUrl } from './app/pictures'
import { fileName, layerDocument, levelName, LEVEL_RANK, pickFile, type Choice, type CoreOptionsView, type CustomControl, type Issue, type Level, type OptionInfo, type Preset, type Report, type Schema, type SettingDef, type SettingsApi, type SettingsHost, type SettingsView } from './settings'
import { saveData, saveRoute } from './app/host/download'
import { HelpLink } from './app/host/components/HelpLink'
import { padHasLight } from './input'

// The panels of the game menu and of the settings page. They're drawn from what the
// server describes, and every control works with touch, a mouse, arrow keys, a TV remote
// and a controller. Left and right change a value, because up and down are for moving on.

export type LevelChoice = { level: Level; label: string }

// A value and arrows, because a drop-down can't be used from a sofa.
export function Cycler({ label, value, options, onChange, disabled }: { label: string; value: string; options: Choice[]; onChange: (v: string) => void; disabled?: boolean }) {
  const i = Math.max(0, options.findIndex((o) => o.value === value))
  const step = (d: number) => onChange(options[(i + d + options.length) % options.length].value)
  const key = (e: RKeyboardEvent) => {
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault()
      e.stopPropagation()
      step(e.key === 'ArrowLeft' ? -1 : 1)
    }
  }
  const shown = options.find((o) => o.value === value)?.label ?? value
  return (
    <span className="wp-cycler">
      <button type="button" className="wp-cycler-arrow" aria-hidden="true" tabIndex={-1} disabled={disabled} onClick={() => step(-1)}>‹</button>
      <button type="button" className="wp-cycler-value" disabled={disabled} onClick={() => step(1)} onKeyDown={key} aria-label={`${label}: ${shown}. Left and right change it.`}>{shown}</button>
      <button type="button" className="wp-cycler-arrow" aria-hidden="true" tabIndex={-1} disabled={disabled} onClick={() => step(1)}>›</button>
    </span>
  )
}

export function Slider({ label, value, min, max, step, unit, onChange }: { label: string; value: number; min: number; max: number; step: number; unit?: string; onChange: (v: number) => void }) {
  const clean = (v: number) => Number(Math.max(min, Math.min(max, Math.round(v / step) * step)).toFixed(4))
  // A controller's arrows are made-up key presses, which a slider on its own ignores.
  const key = (e: RKeyboardEvent) => {
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault()
      e.stopPropagation()
      onChange(clean(value + (e.key === 'ArrowLeft' ? -step : step)))
    }
  }
  const shown = step >= 1 || unit ? `${Number(value.toFixed(2))}${unit || ''}` : value.toFixed(2)
  return (
    <span className="wp-slider">
      <input type="range" aria-label={label} min={min} max={max} step={step} value={value} style={{ '--wp-pct': `${max > min ? ((value - min) / (max - min)) * 100 : 0}%` } as React.CSSProperties} onChange={(e) => onChange(clean(Number(e.target.value)))} onKeyDown={key} />
      <output>{shown}</output>
    </span>
  )
}

// A list that couldn't be read, which is not the same as an empty one.
function LoadFailed({ text, retry }: { text: string; retry: () => void }) {
  return <div className="wp-row wp-wrap" role="alert"><span className="wp-grow">{text}</span><button type="button" className="wp-btn" onClick={retry}>Try again</button></div>
}

export function Back({ onClick, label = 'Back' }: { onClick: () => void; label?: string }) {
  return <div className="wp-row"><span className="wp-grow" /><button type="button" className="wp-btn" onClick={onClick}>{label}</button></div>
}

// A row of consoles to choose from, on one line that scrolls. The chosen one starts in view.
export function ConsoleChips({ consoles, chosen, onChoose, first, label = 'Which console' }: { consoles: { id: string; short: string; name?: string }[]; chosen: string; onChoose: (id: string) => void; first?: string; label?: string }) {
  const row = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = row.current?.querySelector<HTMLElement>('[aria-pressed=true]')
    if (el && row.current) row.current.scrollLeft = el.offsetLeft - row.current.offsetLeft - (row.current.clientWidth - el.offsetWidth) / 2
  }, [chosen])
  const chip = (id: string, text: string, title?: string) => <button key={id} type="button" aria-pressed={id === chosen} title={title} className={'wp-chip' + (id === chosen ? ' on' : '')} onClick={() => onChoose(id)}>{text}</button>
  return (
    <div ref={row} className="wp-scroller" role="group" aria-label={label}>
      {first && chip('', first)}
      {consoles.map((c) => chip(c.id, c.short, c.name))}
    </div>
  )
}

// Which level a change applies to.
export function LevelPicker({ levels, level, onChange }: { levels: LevelChoice[]; level: Level; onChange: (l: Level) => void }) {
  if (levels.length < 2) return null
  return (
    <div className="wp-chips">
      <span className="wp-chips-label" id="wp-levels-label">Changes apply to</span>
      <div className="wp-levels" role="group" aria-labelledby="wp-levels-label">
        {levels.map((l) => <button key={l.level} type="button" className={'wp-chip' + (l.level === level ? ' on' : '')} aria-pressed={l.level === level} onClick={() => onChange(l.level)}>{l.label}</button>)}
      </div>
    </div>
  )
}

// Some settings only mean something when another is set.
const shownWhen: Record<string, (v: Record<string, unknown>) => boolean> = {
  'display.aspectCustom': (v) => v['display.aspect'] === 'custom',
  'display.bezelColor': (v) => v['display.bezel'] === 'color',
  'display.bezelImage': (v) => v['display.bezel'] === 'image',
  'display.bezelInset': (v) => v['display.bezel'] !== 'none',
  'osd.corner': (v) => v['osd.on'] === true,
  'osd.size': (v) => v['osd.on'] === true,
  'emulation.rewindSeconds': (v) => v['emulation.rewind'] === true,
  'hotkeys.padModifier': (v) => v['hotkeys.padCombos'] !== false,
  'controller.lights': () => padHasLight(),
}

function KeyCapture({ def, value, onChange }: { def: SettingDef; value: string; onChange: (v: string) => void }) {
  const [listening, setListening] = useState(false)
  useEffect(() => {
    if (!listening) return
    const key = (e: KeyboardEvent) => {
      e.preventDefault()
      e.stopPropagation()
      setListening(false)
      if (e.code === 'Escape') return
      if (def.choices?.some((c) => c.value === e.code)) onChange(e.code)
    }
    window.addEventListener('keydown', key, true)
    return () => window.removeEventListener('keydown', key, true)
  }, [listening, def, onChange])
  const shown = def.choices?.find((c) => c.value === value)?.label ?? value
  return <button type="button" className="wp-btn wp-keycap" onClick={() => setListening(true)} aria-label={`${def.label}: ${shown || 'not set'}. Press to change.`}>{listening ? 'Press a key…' : shown || 'Not set'}</button>
}

// The module's own pictures are asked for, not linked: a view has no address for a route (app/pictures.ts).
export function BezelImage({ id, className }: { id: number | string; className?: string }) {
  const src = useBinaryUrl(`/modules/wittyplay/game-bezels/${id}`)
  return src ? <img className={className} src={src} alt="" loading="lazy" /> : <span className="wp-bezel-wait" aria-hidden="true" />
}

function SlotThumb({ itemId, slot, version }: { itemId: number; slot: number; version: number }) {
  const src = useBinaryUrl(`/modules/wittyplay/games/${itemId}/saves/${slot}/thumb`, version)
  return src ? <img src={src} alt="" /> : <span className="wp-slot-empty" />
}

function BezelPicker({ host, value, onChange, say }: { host: SettingsHost; value: number; onChange: (id: number) => void; say: (t: string) => void }) {
  type Bezel = { id: number; name: string; width: number; height: number }
  const [list, setList] = useState<Bezel[]>([])
  useEffect(() => { host.request<Bezel[]>('GET', '/modules/wittyplay/game-bezels').then(setList).catch(() => {}) }, [host])
  const add = async () => {
    const f = await pickFile('image/png,image/jpeg,image/webp')
    if (!f) return
    try {
      const r = await host.upload<{ id: number; bezels: Bezel[] }>('POST', `/modules/wittyplay/game-bezels?name=${encodeURIComponent(f.name)}`, f)
      setList(r.bezels)
      onChange(r.id)
    } catch (e: any) { say(e?.message || 'That image couldn’t be used') }
  }
  const remove = async (id: number) => {
    try {
      await host.request('DELETE', `/modules/wittyplay/game-bezels/${id}`)
      setList((l) => l.filter((b) => b.id !== id))
      if (value === id) onChange(0)
    } catch (e: any) { say(e?.message || 'That didn’t work') }
  }
  return (
    <div className="wp-bezels">
      {list.map((b) => (
        <span key={b.id} className={'wp-bezel-pick' + (b.id === value ? ' on' : '')}>
          <button type="button" onClick={() => onChange(b.id)} aria-pressed={b.id === value} aria-label={`Use ${b.name}`}><BezelImage id={b.id} /></button>
          <button type="button" className="wp-link" onClick={() => void remove(b.id)} aria-label={`Remove ${b.name}`}>Remove</button>
        </span>
      ))}
      <button type="button" className="wp-btn" onClick={() => void add()}>Add an image…</button>
      <p className="wp-muted wp-small">PNG, JPEG or WebP, up to 16 MB. It stays yours: nobody else on this server can see it.</p>
    </div>
  )
}

function SettingControl({ def, value, onChange, host, say }: { def: SettingDef; value: unknown; onChange: (v: unknown) => void; host: SettingsHost; say: (t: string) => void }) {
  switch (def.kind) {
    case 'toggle':
      return <label className="wp-toggle"><input type="checkbox" checked={value === true} onChange={(e) => onChange(e.target.checked)} aria-label={def.label} /><span aria-hidden="true">{value === true ? 'On' : 'Off'}</span></label>
    case 'choice':
      if (def.key.startsWith('hotkeys.key.')) return <KeyCapture def={def} value={String(value ?? '')} onChange={onChange} />
      return <Cycler label={def.label} value={String(value)} options={def.choices || []} onChange={onChange} />
    case 'slider':
      return <Slider label={def.label} value={typeof value === 'number' ? value : 0} min={def.min ?? 0} max={def.max ?? 1} step={def.step ?? 0.1} unit={def.unit} onChange={onChange} />
    case 'color':
      return <input type="color" className="wp-color" aria-label={def.label} value={String(value)} onChange={(e) => onChange(e.target.value)} />
    case 'bezel':
      return <BezelPicker host={host} value={typeof value === 'number' ? value : 0} onChange={onChange} say={say} />
  }
  return null
}

// Why a value is what it is. A setting at a more specific level beats this one, and
// people need to be told, or their change appears to do nothing.
function SourceNote({ source, level, consoleName, onClear }: { source: string; level: Level; consoleName: string; onClear: (at: Level) => void }) {
  const here = source === level
  const higher = (LEVEL_RANK[source] ?? 0) > (LEVEL_RANK[level] ?? 0)
  const canClear = source !== 'builtin'
  if (!canClear) return null
  return (
    <span className={'wp-source' + (higher ? ' wp-source-over' : '')}>
      {here ? `Set for ${levelName(source, consoleName)}` : higher ? `${levelName(source, consoleName)} has its own value, which wins` : `From ${levelName(source, consoleName)}`}
      {(here || higher) && <button type="button" className="wp-link" onClick={() => onClear(source as Level)} aria-label={`Reset this for ${levelName(source, consoleName)}`}>Reset</button>}
    </span>
  )
}

export function SettingsPanel({ schema, api, view, groups, level, levels, onLevel, consoleName, host, say, presets }: {
  schema: Schema; api: SettingsApi; view: SettingsView; groups: string[]; level: Level; levels: LevelChoice[]; onLevel: (l: Level) => void
  consoleName: string; host: SettingsHost; say: (t: string) => void; presets?: Preset[]
}) {
  const v = view.resolved.values
  const defs = schema.settings.filter((d) => groups.includes(d.group) && (shownWhen[d.key]?.(v) ?? true))
  const sections: { title: string; defs: SettingDef[] }[] = []
  for (const d of defs) {
    const t = d.section || ''
    const last = sections[sections.length - 1]
    if (last && last.title === t) last.defs.push(d)
    else sections.push({ title: t, defs: [d] })
  }
  const lim = view.limits
  const note = (d: SettingDef) => {
    if (d.key === 'emulation.ffSpeed') return `This server allows up to ${lim.maxSpeed}×.`
    if (d.key === 'emulation.rewind' && lim.rewindBytes === 0) return 'This server has rewind turned off.'
    if (d.key === 'emulation.runAhead' && !lim.runAhead) return 'This server has run-ahead turned off.'
    if (d.motion && reducedMotion()) return 'Off while your device asks for reduced motion.'
    return ''
  }
  return (
    <>
      <LevelPicker levels={levels} level={level} onChange={onLevel} />
      {presets && presets.length > 0 && (
        <div className="wp-chips">
          <span className="wp-chips-label" id="wp-presets-label">Start from a look</span>
          <div className="wp-presets" role="group" aria-labelledby="wp-presets-label">
            {presets.map((p) => <button key={p.name} type="button" className="wp-chip" title={p.description} onClick={() => api.applyPreset(level, p).then(() => say(`${p.name} applied`), (e) => say(e?.message || 'That didn’t work'))}>{p.name}</button>)}
          </div>
        </div>
      )}
      {sections.map((s, i) => (
        <section key={i} className="wp-section">
          {s.title && s.title !== s.defs[0].label && <h3>{s.title}</h3>}
          {s.defs.map((d) => (
            <div key={d.key} className={'wp-setting wp-kind-' + d.kind}>
              <div className="wp-setting-text">
                <b>{d.label}</b>
                {d.help && <small className="wp-muted">{d.help}</small>}
                {d.caution && <small className="wp-caution" role="note"><span aria-hidden="true">⚠ </span>{d.caution}</small>}
                {note(d) && <small className="wp-muted">{note(d)}</small>}
                <SourceNote source={view.resolved.sources[d.key]} level={level} consoleName={consoleName} onClear={(at) => api.set(at, d.key, null)} />
              </div>
              <SettingControl def={d} value={v[d.key]} onChange={(x) => api.set(level, d.key, x)} host={host} say={say} />
            </div>
          ))}
        </section>
      ))}
    </>
  )
}

// ---- core options ----

const optionChoices = (o: OptionInfo): Choice[] => o.choices.map((c, i) => ({ value: c, label: o.labels?.[i] || c }))

function CustomControlRow({ c, value, known, onChange }: { c: CustomControl; value: string; known: boolean; onChange: (v: string) => void }) {
  if (c.type === 'toggle') {
    const on = c.on ?? 'enabled', off = c.off ?? 'disabled'
    return (
      <div className="wp-setting">
        <div className="wp-setting-text"><b>{c.label}</b>{c.help && <small className="wp-muted">{c.help}</small>}{!known && <small className="wp-caution">This core has no such option, so this does nothing here.</small>}</div>
        <label className="wp-toggle"><input type="checkbox" aria-label={c.label} checked={value === on} onChange={(e) => onChange(e.target.checked ? on : off)} /><span aria-hidden="true">{value === on ? 'On' : 'Off'}</span></label>
      </div>
    )
  }
  const options = c.choices || []
  if (c.type === 'slider') {
    const at = Math.max(0, options.findIndex((o) => o.value === value))
    return (
      <div className="wp-setting wp-kind-slider">
        <div className="wp-setting-text"><b>{c.label}</b>{c.help && <small className="wp-muted">{c.help}</small>}{!known && <small className="wp-caution">This core has no such option, so this does nothing here.</small>}</div>
        <span className="wp-slider">
          <input type="range" aria-label={c.label} min={0} max={options.length - 1} step={1} value={at} onChange={(e) => onChange(options[Number(e.target.value)].value)}
            onKeyDown={(e) => { if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') { e.preventDefault(); e.stopPropagation(); const n = Math.max(0, Math.min(options.length - 1, at + (e.key === 'ArrowLeft' ? -1 : 1))); onChange(options[n].value) } }} />
          <output>{options[at]?.label ?? value}</output>
        </span>
      </div>
    )
  }
  return (
    <div className="wp-setting">
      <div className="wp-setting-text"><b>{c.label}</b>{c.help && <small className="wp-muted">{c.help}</small>}{!known && <small className="wp-caution">This core has no such option, so this does nothing here.</small>}</div>
      <Cycler label={c.label} value={value} options={options} onChange={onChange} />
    </div>
  )
}

export function CorePanel({ host, itemId, api, view, level, levels, onLevel, consoleName, say, onJson, onRestart }: {
  host: SettingsHost; itemId: number; api: SettingsApi; view: SettingsView; level: Level; levels: LevelChoice[]; onLevel: (l: Level) => void; consoleName: string; say: (t: string) => void; onJson: () => void
  onRestart?: () => void // during a game: start it again, on the core just chosen
}) {
  const [core, setCore] = useState<CoreOptionsView | null>(null)
  const [filter, setFilter] = useState('')
  const [failed, setFailed] = useState(false)
  const load = useCallback(() => host.request<CoreOptionsView>('GET', `/modules/wittyplay/games/${itemId}/core-options`).then((c) => { setFailed(false); setCore(c) }).catch((e) => { setFailed(true); say(e?.message || 'The core’s options couldn’t be read') }), [host, itemId, say])
  useEffect(() => { void load() }, [load])
  // Changing one option can make a core hide or show others.
  const refreshTimer = useRef(0)
  const refreshSoon = () => { window.clearTimeout(refreshTimer.current); refreshTimer.current = window.setTimeout(() => void load(), 700) }
  useEffect(() => () => window.clearTimeout(refreshTimer.current), [])
  const res = view.resolved
  const offered = new Map((core?.options || []).map((o) => [o.key, o]))
  // What a core ignored isn't what it's using, so that's not what to show.
  const valueOf = (key: string, fallback: string) => {
    const chosen = res.coreOptions[key]
    const offer = offered.get(key)
    if (chosen !== undefined && (!offer || offer.choices.includes(chosen))) return chosen
    return core?.running[key] ?? fallback
  }
  // What a core has hidden doesn't apply just now, unless someone's looking for it.
  const list = (core?.options || []).filter((o) => (filter ? (o.label + ' ' + o.key + ' ' + (o.category || '')).toLowerCase().includes(filter.toLowerCase()) : !o.hidden))
  const groups: { title: string; options: OptionInfo[] }[] = []
  for (const o of list) {
    const title = o.category || ''
    const found = groups.find((g) => g.title === title)
    if (found) found.options.push(o)
    else groups.push({ title, options: [o] })
  }
  // Which core plays this game, and the app's picker to change it. During a game, the picker
  // offers to restart on the new one; its options are listed here from then on.
  const [choosing, setChoosing] = useState(false)
  const changeCore = async () => {
    if (!host.chooseCore || choosing) return
    setChoosing(true)
    try {
      const answer = await host.chooseCore()
      if (answer === 'restart' && onRestart) { onRestart(); return }
      if (answer !== 'none') void load()
    } finally { setChoosing(false) }
  }
  if (!core) return failed ? <LoadFailed text="The core’s options couldn’t be read." retry={() => { setFailed(false); void load() }} /> : <p className="wp-muted" role="status">Asking the core…</p>
  return (
    <>
      {host.chooseCore && (
        <div className="wp-row wp-core-pick">
          <span className="wp-grow"><span className="wp-muted">Core</span> <b>{core.coreName || core.core || 'None yet'}</b></span>
          <button type="button" className="wp-btn" disabled={choosing} onClick={() => void changeCore()}>Change core</button>
        </div>
      )}
      <LevelPicker levels={levels} level={level} onChange={onLevel} />
      {!core.known && <p className="wp-muted">This core hasn’t said what options it has. Start the game once and they’ll be listed here.</p>}
      {res.presets.length > 0 && (
        <section className="wp-section">
          <h3>Your presets</h3>
          <div className="wp-presets">{res.presets.map((p) => <button key={p.name} type="button" className="wp-chip" title={p.description} onClick={() => api.applyPreset(level, p).then(() => { say(`${p.name} applied`); void load() }, (e) => say(e?.message || 'That didn’t work'))}>{p.name}</button>)}</div>
        </section>
      )}
      {res.controls.length > 0 && (
        <section className="wp-section">
          <h3>Your controls</h3>
          {res.controls.map((c) => <CustomControlRow key={c.option + c.label} c={c} known={offered.has(c.option) || !core.known} value={valueOf(c.option, offered.get(c.option)?.default ?? '')} onChange={(x) => api.setOption(level, c.option, x)} />)}
        </section>
      )}
      {(core.options.length > 12) && <input className="wp-input" type="search" placeholder="Find an option…" aria-label="Find an option" value={filter} onChange={(e) => setFilter(e.target.value)} />}
      {groups.map((g) => (
        <section key={g.title} className="wp-section">
          {core.known && <h3>{g.title || `${core.core} options`}</h3>}
          {g.options.map((o) => {
            const source = res.coreSources[o.key]
            return (
              <div key={o.key} className="wp-setting">
                <div className="wp-setting-text">
                  <b>{o.label || o.key}</b>
                  {o.info && <small className="wp-muted">{o.info}</small>}
                  <small className="wp-muted wp-mono">{o.key}</small>
                  {o.hidden && <small className="wp-muted">The core says this doesn’t apply just now.</small>}
                  {source && <SourceNote source={source} level={level} consoleName={consoleName} onClear={(at) => api.setOption(at, o.key, null)} />}
                </div>
                <Cycler label={o.label || o.key} value={valueOf(o.key, o.default)} options={optionChoices(o)} onChange={(x) => { api.setOption(level, o.key, x); refreshSoon() }} />
              </div>
            )
          })}
        </section>
      ))}
      {core.ignored.length > 0 && (
        <section className="wp-section" aria-label="Set but ignored">
          <h3>Set, but ignored by this core</h3>
          <ul className="wp-issues">{core.ignored.map((x, i) => <li key={i}><code>{x.path}</code>: {x.message}</li>)}</ul>
        </section>
      )}
      {core.known && <p className="wp-muted wp-small">A core may only pick up some options the next time the game starts.</p>}
      <button type="button" className="wp-btn" onClick={onJson}>Custom settings file (JSON)…</button>
    </>
  )
}

// ---- the JSON editor ----

const TEMPLATE = `{
  "wittyplay": 1,
  "settings": {
    "display.scanlines": 0.4
  },
  "coreOptions": {
  },
  "controls": [
    { "label": "My control", "type": "toggle", "option": "the_core_option", "on": "enabled", "off": "disabled" }
  ],
  "presets": [
    { "name": "My preset", "settings": { "display.scaling": "pixel" }, "coreOptions": { } }
  ]
}
`

export function JsonEditor({ host, api, view, scope, level, levels, onLevel, consoleName, title, say, itemId, onDirty }: {
  host: SettingsHost; api: SettingsApi; view: SettingsView; scope: { console?: string; item?: number }; level: Level; levels: LevelChoice[]; onLevel: (l: Level) => void; consoleName: string; title: string; say: (t: string) => void; itemId?: number; onDirty?: (dirty: boolean) => void
}) {
  const [text, setText] = useState(() => layerDocument(view.layers[level]))
  const [report, setReport] = useState<Report | null>(null)
  const [dirty, setDirty] = useState(false)
  const [core, setCore] = useState<CoreOptionsView | null>(null)
  const [filter, setFilter] = useState('')
  const [confirmReset, setConfirmReset] = useState(false)
  const box = useRef<HTMLTextAreaElement>(null)
  const gutter = useRef<HTMLDivElement>(null)
  const seq = useRef(0)
  // The menu around this asks before closing over unsaved work.
  useEffect(() => { onDirty?.(dirty) }, [dirty, onDirty])
  useEffect(() => () => { onDirty?.(false) }, [onDirty])

  // Moving to another level shows that level's file.
  useEffect(() => { setText(layerDocument(view.layers[level])); setDirty(false); setReport(null); setConfirmReset(false) }, [level]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (itemId) host.request<CoreOptionsView>('GET', `/modules/wittyplay/games/${itemId}/core-options`).then(setCore).catch(() => {}) }, [host, itemId])

  const check = useCallback(async (src: string) => {
    const n = ++seq.current
    try {
      const r = await host.request<{ report: Report }>('POST', '/modules/wittyplay/games/settings/validate', { document: src, ...scope })
      if (n === seq.current) setReport(r.report)
    } catch { /* it's checked again on saving */ }
  }, [host, scope])
  // Checks follow typing, once it pauses.
  useEffect(() => {
    if (!dirty) return
    const t = setTimeout(() => void check(text), 450)
    return () => clearTimeout(t)
  }, [text, dirty, check])

  const lines = useMemo(() => text.split('\n').length, [text])
  const badLines = useMemo(() => new Set((report?.errors || []).map((e) => e.line)), [report])
  const warnLines = useMemo(() => new Set((report?.ignored || []).map((e) => e.line)), [report])

  const goTo = (issue: Issue) => {
    const el = box.current
    if (!el || !issue.line) return
    let at = 0
    for (let l = 1; l < issue.line; l++) at = text.indexOf('\n', at) + 1
    el.focus()
    el.setSelectionRange(at, Math.max(at, text.indexOf('\n', at)))
    el.scrollTop = (issue.line - 3) * 20
  }

  const save = async () => {
    try {
      const v = await api.saveDocument(level, text)
      setDirty(false)
      setReport({ errors: [], ignored: v.ignored || [] })
      setText(layerDocument(v.layers[level]))
      say('Saved')
    } catch (e: any) {
      if (e?.data?.report) setReport(e.data.report)
      else void check(text)
      say(e?.message || 'That couldn’t be saved')
    }
  }
  const importFile = async () => {
    const f = await pickFile('.json,application/json')
    if (!f) return
    if (f.size > 256 * 1024) { say('That file is too large: 256 KB at most'); return }
    const t = await f.text()
    setText(t)
    setDirty(true)
    void check(t)
    say('Check it, then press Save')
  }
  const exportFile = () => { void saveData(`${fileName(title)}.wittyplay.json`, 'application/json', text).catch((e) => say(e?.message || 'That didn’t work')) }
  const insert = (snippet: string) => {
    const el = box.current
    if (!el) return
    const s = el.selectionStart ?? text.length
    const next = text.slice(0, s) + snippet + text.slice(el.selectionEnd ?? s)
    setText(next)
    setDirty(true)
    requestAnimationFrame(() => { el.focus(); el.setSelectionRange(s + snippet.length, s + snippet.length) })
  }
  const issues = [...(report?.errors || []).map((x) => ({ ...x, bad: true })), ...(report?.ignored || []).map((x) => ({ ...x, bad: false }))].sort((a, b) => (a.line || 0) - (b.line || 0))
  const options = (core?.options || []).filter((o) => !filter || (o.label + ' ' + o.key).toLowerCase().includes(filter.toLowerCase()))
  return (
    <>
      <LevelPicker levels={levels} level={level} onChange={onLevel} />
      <p className="wp-muted wp-small">The settings for {levelName(level, consoleName)}, as a file you can edit, keep and share. It can only hold settings and core options. It can’t run anything, name files, or reach the network.</p>
      <div className="wp-json">
        <div ref={gutter} className="wp-json-gutter" aria-hidden="true">
          {Array.from({ length: lines }, (_, i) => <div key={i} className={badLines.has(i + 1) ? 'bad' : warnLines.has(i + 1) ? 'warn' : ''}>{i + 1}</div>)}
        </div>
        <textarea ref={box} className="wp-json-text" spellCheck={false} wrap="off" aria-label={`Settings file for ${levelName(level, consoleName)}`} value={text}
          onChange={(e) => { setText(e.target.value); setDirty(true) }}
          onScroll={(e) => { if (gutter.current) gutter.current.scrollTop = e.currentTarget.scrollTop }} />
      </div>
      {issues.length > 0 && (
        <ul className="wp-issues" aria-live="polite">
          {issues.map((x, i) => (
            <li key={i} className={x.bad ? 'bad' : 'warn'}>
              <button type="button" className="wp-link" onClick={() => goTo(x)}>{x.line ? `Line ${x.line}` : 'File'}</button>{' '}
              {x.message}
            </li>
          ))}
        </ul>
      )}
      {report && issues.length === 0 && <p className="wp-muted wp-small" role="status">No problems found.</p>}
      <div className="wp-row wp-wrap">
        <button type="button" className="wp-btn primary" onClick={() => void save()} disabled={(report?.errors.length || 0) > 0}>Save</button>
        <button type="button" className="wp-btn" onClick={() => void check(text)}>Check</button>
        <button type="button" className="wp-btn" onClick={() => void importFile()}>Open a file…</button>
        <button type="button" className="wp-btn" onClick={exportFile}>Download</button>
        <button type="button" className="wp-btn" onClick={() => { setText(TEMPLATE); setDirty(true) }}>Example</button>
        {!confirmReset
          ? <button type="button" className="wp-btn" onClick={() => setConfirmReset(true)}>Reset…</button>
          : <button type="button" className="wp-btn danger" onClick={() => void api.reset(level).then(() => { setText(layerDocument(undefined)); setDirty(false); setReport(null); setConfirmReset(false); say(`Reset ${levelName(level, consoleName)}`) }, (e) => say(e?.message || 'That didn’t work'))}>Really reset {levelName(level, consoleName)}</button>}
      </div>
      {core && core.options.length > 0 && (
        <details className="wp-section">
          <summary>What {core.core} accepts ({core.options.length})</summary>
          <input className="wp-input" type="search" placeholder="Find an option…" aria-label="Find an option" value={filter} onChange={(e) => setFilter(e.target.value)} />
          <ul className="wp-accepts">
            {options.map((o) => (
              <li key={o.key}>
                <button type="button" className="wp-link wp-mono" onClick={() => insert(`"${o.key}": "${o.default}"`)} aria-label={`Insert ${o.key}`}>{o.key}</button>
                <small className="wp-muted">{o.label}: {o.choices.join(', ')}{o.hidden ? ' (hidden by the core just now)' : ''}</small>
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  )
}

// ---- cheats ----

type Cheat = { label: string; code: string; enabled: boolean }

export function CheatsPanel({ host, itemId, title, say }: { host: SettingsHost; itemId: number; title: string; say: (t: string) => void }) {
  const [list, setList] = useState<Cheat[] | null>(null)
  const [label, setLabel] = useState('')
  const [code, setCode] = useState('')
  const [failed, setFailed] = useState(false)
  const load = useCallback(() => { setFailed(false); host.request<Cheat[]>('GET', `/modules/wittyplay/games/${itemId}/cheats`).then(setList).catch(() => setFailed(true)) }, [host, itemId])
  useEffect(load, [load])
  // What the server refuses comes back off the list, so the list says what's really kept.
  const put = async (next: Cheat[]) => {
    const before = list
    setList(next)
    try {
      setList(await host.request<Cheat[]>('PUT', `/modules/wittyplay/games/${itemId}/cheats`, { cheats: next }))
      return true
    } catch (e: any) {
      setList(before)
      say(e?.message || 'That couldn’t be saved')
      return false
    }
  }
  const add = async () => {
    if (!code.trim() || !list) return
    if (!await put([...list, { label: label.trim() || code.trim(), code: code.trim(), enabled: true }])) return
    setLabel('')
    setCode('')
  }
  const importFile = async () => {
    const f = await pickFile('.cht,.txt,text/plain')
    if (!f || !list) return
    try {
      const r = await host.upload<{ cheats: Cheat[]; skipped: number }>('POST', `/modules/wittyplay/games/${itemId}/cheats/import`, f)
      if (await put([...list, ...r.cheats])) say(`${r.cheats.length} added${r.skipped ? `, ${r.skipped} couldn’t be read` : ''}`)
    } catch (e: any) { say(e?.message || 'That file couldn’t be read') }
  }
  if (!list) return failed ? <LoadFailed text="Your cheats couldn’t be read." retry={load} /> : <p className="wp-muted" role="status">Loading…</p>
  return (
    <>
      <p className="wp-muted wp-small">Your own codes, for you only. They go to the core’s cheat system, and not every core has one that works. Nothing comes with this server.</p>
      {list.length === 0 && <p className="wp-muted">No cheats for this game yet.</p>}
      <ul className="wp-list">
        {list.map((c, i) => (
          <li key={i} className="wp-setting">
            <div className="wp-setting-text"><b>{c.label}</b><small className="wp-muted wp-mono">{c.code}</small></div>
            <label className="wp-toggle"><input type="checkbox" checked={c.enabled} aria-label={c.label} onChange={(e) => void put(list.map((x, j) => (j === i ? { ...x, enabled: e.target.checked } : x)))} /><span aria-hidden="true">{c.enabled ? 'On' : 'Off'}</span></label>
            <button type="button" className="wp-link" aria-label={`Remove ${c.label}`} onClick={() => void put(list.filter((_, j) => j !== i))}>Remove</button>
          </li>
        ))}
      </ul>
      <div className="wp-add">
        <input className="wp-input" placeholder="Name" aria-label="Cheat name" value={label} maxLength={120} onChange={(e) => setLabel(e.target.value)} />
        <input className="wp-input wp-mono" placeholder="Code" aria-label="Cheat code" value={code} maxLength={2048} onChange={(e) => setCode(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') void add() }} />
        <button type="button" className="wp-btn" disabled={!code.trim()} onClick={() => void add()}>Add</button>
      </div>
      <div className="wp-row wp-wrap">
        <button type="button" className="wp-btn" onClick={() => void importFile()}>Add from a file…</button>
        <button type="button" className="wp-btn" disabled={!list.length} onClick={() => void saveData(`${fileName(title)} cheats.json`, 'application/json', JSON.stringify(list, null, 2))}>Download</button>
      </div>
    </>
  )
}

// ---- patches ----

type Patch = { id: number; name: string; kind: string; size: number; enabled: boolean }

export function PatchesPanel({ host, itemId, say, onRestart }: { host: SettingsHost; itemId: number; say: (t: string) => void; onRestart?: () => void }) {
  const [list, setList] = useState<Patch[] | null>(null)
  const [changed, setChanged] = useState(false)
  const [failed, setFailed] = useState(false)
  const load = useCallback(() => { setFailed(false); host.request<Patch[]>('GET', `/modules/wittyplay/games/${itemId}/patches`).then(setList).catch(() => setFailed(true)) }, [host, itemId])
  useEffect(load, [load])
  const add = async () => {
    const f = await pickFile('.ips,.bps')
    if (!f) return
    try {
      setList(await host.upload<Patch[]>('POST', `/modules/wittyplay/games/${itemId}/patches?name=${encodeURIComponent(f.name)}`, f))
      setChanged(true)
    } catch (e: any) { say(e?.message || 'That patch couldn’t be used') }
  }
  const toggle = async (p: Patch, on: boolean) => {
    try {
      await host.request('PUT', `/modules/wittyplay/games/${itemId}/patches/${p.id}`, { enabled: on })
      setList((l) => l!.map((x) => (x.id === p.id ? { ...x, enabled: on } : x)))
      setChanged(true)
    } catch (e: any) { say(e?.message || 'That didn’t work') }
  }
  const remove = async (p: Patch) => {
    try {
      await host.request('DELETE', `/modules/wittyplay/games/${itemId}/patches/${p.id}`)
      setList((l) => l!.filter((x) => x.id !== p.id))
      setChanged(true)
    } catch (e: any) { say(e?.message || 'That didn’t work') }
  }
  if (!list) return failed ? <LoadFailed text="Your patches couldn’t be read." retry={load} /> : <p className="wp-muted" role="status">Loading…</p>
  return (
    <>
      <p className="wp-muted wp-small">IPS and BPS patches of your own, such as translations and fixes. They’re applied to a copy each time the game starts: your game file is never changed, and they’re for you only. <HelpLink to="games#patches-and-uploads">How patches work</HelpLink></p>
      {list.length === 0 && <p className="wp-muted">No patches for this game yet.</p>}
      <ul className="wp-list">
        {list.map((p) => (
          <li key={p.id} className="wp-setting">
            <div className="wp-setting-text"><b>{p.name}</b><small className="wp-muted">{p.kind.toUpperCase()}, {Math.ceil(p.size / 1024)} KB</small></div>
            <label className="wp-toggle"><input type="checkbox" checked={p.enabled} aria-label={p.name} onChange={(e) => void toggle(p, e.target.checked)} /><span aria-hidden="true">{p.enabled ? 'On' : 'Off'}</span></label>
            <button type="button" className="wp-link" aria-label={`Remove ${p.name}`} onClick={() => void remove(p)}>Remove</button>
          </li>
        ))}
      </ul>
      <button type="button" className="wp-btn" onClick={() => void add()}>Add a patch…</button>
      {changed && (onRestart
        ? <div className="wp-row wp-wrap"><span className="wp-muted wp-small wp-grow">This takes effect when the game next starts.</span><button type="button" className="wp-btn" onClick={onRestart}>Restart the game</button></div>
        : <p className="wp-muted wp-small">This takes effect when the game next starts.</p>)}
    </>
  )
}

// ---- saved states ----

export type { SaveSlot } from './saves'


export const slotName = (n: number, schema?: Schema | null) => slotNameOf(n, schema)

// Save asks for a name first (the date and time now, to start with) and then a slot. A slot that has a save asks
// before it goes, naming the one replaced. Every save can be renamed from here; the name is kept on the server.
export function SlotsPanel({ host, schema, itemId, kind, confirm, act, say, onDone, core }: {
  host: SettingsHost; schema: Schema | null; itemId: number; kind: 'save' | 'load'; confirm: boolean; act: (n: number, name: string) => Promise<void>; say: (t: string) => void; onDone: (closed: boolean) => void; core?: string
}) {
  const [slots, setSlots] = useState<SaveSlot[] | null>(null)
  const [busy, setBusy] = useState(false)
  const [arming, setArming] = useState(-1)
  const [manage, setManage] = useState(false)
  const [name, setName] = useState(() => defaultSaveName())
  const [renaming, setRenaming] = useState(-1)
  const [newName, setNewName] = useState('')
  const [failed, setFailed] = useState(false)
  const load = useCallback(() => host.request<SaveSlot[]>('GET', `/modules/wittyplay/games/${itemId}/saves`).then((l) => { setFailed(false); setSlots(statesOf(l)) }).catch(() => setFailed(true)), [host, itemId])
  useEffect(() => { void load() }, [load])
  // The list arrives after the screen opens, and that's where a remote should start.
  const list = useRef<HTMLDivElement>(null)
  const found = slots !== null
  useEffect(() => { if (found) list.current?.querySelector<HTMLElement>('.wp-slot:not([disabled])')?.focus({ preventScroll: true }) }, [found])
  const back = (sel: string) => requestAnimationFrame(() => list.current?.querySelector<HTMLElement>(sel)?.focus({ preventScroll: true }))
  const named = cleanSaveName(name)
  const go = async (n: number, sure = false) => {
    const occupied = slots?.some((s) => s.slot === n)
    if (kind === 'save' && !saveNameFits(name)) { say(`A name is at most ${MAX_SAVE_NAME} characters`); return }
    if (kind === 'save' && occupied && confirm && !sure) { setArming(n); return }
    setArming(-1)
    setBusy(true)
    try {
      await act(n, kind === 'save' ? named : '')
      const title = kind === 'save' ? (named || slotName(n, schema)) : saveTitle(slots!.find((s) => s.slot === n)!, schema)
      say(kind === 'save' ? `Saved “${title}”` : `Loaded “${title}”`)
      onDone(true)
    } catch (e: any) { say(e?.message || 'That didn’t work') } finally { setBusy(false) }
  }
  const max = schema?.maxSlot ?? 99
  const used = new Set((slots || []).map((s) => s.slot))
  // Every saved slot, and enough empty ones to always have a few to pick.
  const nums: number[] = []
  if (kind === 'save') {
    let empties = 0
    for (let n = 1; n <= max; n++) {
      if (used.has(n)) nums.push(n)
      else if (empties < 6) { nums.push(n); empties++ }
    }
  } else {
    for (const s of slots || []) nums.push(s.slot)
    nums.sort((a, b) => a - b)
  }
  const importTo = async (n: number) => {
    const f = await pickFile('.wpstate,.state,.state1,.state2,.state3,.bin')
    if (!f) return
    try {
      const r = await host.upload<{ warning?: string }>('PUT', `/modules/wittyplay/games/${itemId}/saves/${n}/file`, f)
      say(r.warning || `Imported into ${slotName(n, schema).toLowerCase()}`)
      void load()
    } catch (e: any) { say(e?.message || 'That file couldn’t be used') }
  }
  const remove = async (n: number) => {
    try { await host.request('DELETE', `/modules/wittyplay/games/${itemId}/saves/${n}`); void load() } catch (e: any) { say(e?.message || 'That didn’t work') }
  }
  const rename = async (n: number) => {
    if (!saveNameFits(newName)) { say(`A name is at most ${MAX_SAVE_NAME} characters`); return }
    try {
      const got = await host.request<SaveSlot>('PATCH', `/modules/wittyplay/games/${itemId}/saves/${n}`, { name: cleanSaveName(newName) })
      setSlots((l) => l && l.map((x) => (x.slot === n ? got : x)))
      say(`Renamed to “${saveTitle(got, schema)}”`)
      setRenaming(-1)
      back(`[data-rename="${n}"]`)
    } catch (e: any) { say(e?.message || 'That didn’t work') }
  }
  const nextFree = (() => { for (let n = 1; n <= max; n++) if (!used.has(n)) return n; return 0 })()
  const armed = slots?.find((s) => s.slot === arming)
  return (
    <>
      {kind === 'save' && (
        <details className="wp-save-name">
          <summary>Give it a name (optional)</summary>
          <label className="wp-field">
          <span>Name</span>
          <input type="text" className="wp-input" value={name} maxLength={MAX_SAVE_NAME} onChange={(e) => setName(e.target.value)} autoComplete="off" spellCheck={false}
            onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); list.current?.querySelector<HTMLElement>('.wp-slot:not([disabled])')?.focus() } }} />
          <small className="wp-muted">Then press a box below.</small>
          </label>
        </details>
      )}
      {armed && (
        <ConfirmPanel title={replaceQuestion(armed, schema)} text={`It was saved ${ago(armed.updatedAt).toLowerCase()}, and this save takes its place${named ? ` as “${named}”` : ''}.`} confirm="Replace" busy={busy}
          onCancel={() => { setArming(-1); back(`.wp-slot[data-slot="${armed.slot}"]`) }} onConfirm={() => void go(armed.slot, true)} />
      )}
      {!slots && (failed ? <LoadFailed text="Your saves couldn’t be read." retry={() => { setFailed(false); void load() }} /> : <p className="wp-muted" role="status">Loading…</p>)}
      <div className="wp-slots" ref={list} hidden={!!armed || !slots}>
        {nums.map((n) => {
          const s = slots?.find((x) => x.slot === n)
          const title = s ? saveTitle(s, schema) : slotName(n, schema)
          const when = s ? ago(s.updatedAt) : 'Empty'
          const exact = s ? new Date(s.updatedAt * 1000).toLocaleString() : undefined
          const other = s?.core && core && s.core !== core
          const numbered = n >= 1 && n <= max
          const cue = kind === 'load' ? 'Load' : s ? 'Replace' : 'Save here'
          return (
            <div key={n} className="wp-slot-wrap">
              <button type="button" className="wp-slot" data-slot={n} disabled={busy} onClick={() => void go(n)}
                aria-label={`${kind === 'load' ? 'Load' : s ? 'Replace' : 'Save to'} ${title}${s && s.name ? `, slot ${n}` : ''}: ${when}`}>
                <span className="wp-slot-pic">
                  {s?.hasThumb ? <SlotThumb itemId={itemId} slot={n} version={s.updatedAt} /> : <span className={'wp-slot-empty' + (s ? '' : ' none')} />}
                  {numbered && <span className="wp-slot-num" aria-hidden="true">{n}</span>}
                </span>
                <span className="wp-slot-text">
                  <b>{title}</b>
                  {s ? <time dateTime={new Date(s.updatedAt * 1000).toISOString()} title={exact}>{when}</time> : <small className="wp-muted">Empty</small>}
                  {other && <small className="wp-caution">Made by {s!.core}</small>}
                  <span className="wp-slot-cue" aria-hidden="true">{cue}</span>
                </span>
              </button>
              {renaming === n && s && (
                <form className="wp-row wp-wrap wp-slot-rename" onSubmit={(e) => { e.preventDefault(); void rename(n) }}>
                  <label className="wp-field wp-grow"><span>New name for {slotName(n, schema).toLowerCase()}</span>
                    <input type="text" className="wp-input" value={newName} maxLength={MAX_SAVE_NAME} autoFocus autoComplete="off" spellCheck={false} onChange={(e) => setNewName(e.target.value)}
                      onKeyDown={(e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); setRenaming(-1); back(`[data-rename="${n}"]`) } }} />
                  </label>
                  <button type="submit" className="wp-btn primary">Rename</button>
                  <button type="button" className="wp-btn" onClick={() => { setRenaming(-1); back(`[data-rename="${n}"]`) }}>Cancel</button>
                </form>
              )}
              {manage && s && renaming !== n && (
                <span className="wp-slot-tools">
                  {numbered && <button type="button" className="wp-mini" data-rename={n} onClick={() => { setNewName(s.name || ''); setRenaming(n) }} aria-label={`Rename ${title}`} title="Rename"><svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true"><path fill="currentColor" d="M4 17.2V20h2.8l8.3-8.3-2.8-2.8zm15.7-9.5a1 1 0 000-1.4l-2-2a1 1 0 00-1.4 0l-1.6 1.6 2.8 2.8z" /></svg></button>}
                  <button type="button" className="wp-mini" onClick={() => void saveRoute(`${fileName(title)}.wpstate`, 'application/octet-stream', `/modules/wittyplay/games/${itemId}/saves/${n}/file`).catch((e) => say(e?.message || 'That didn’t work'))} aria-label={`Download ${title}`} title="Download"><svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true"><path fill="currentColor" d="M11 4h2v8.2l3.6-3.6L18 10l-6 6-6-6 1.4-1.4L11 12.2zM5 18h14v2H5z" /></svg></button>
                  <button type="button" className="wp-mini danger" onClick={() => void remove(n)} aria-label={`Delete ${title}`} title="Delete"><svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true"><path fill="currentColor" d="M9 3h6l1 2h4v2H4V5h4zM6 9h12l-1 12H7zm4 2v8h1.6v-8zm2.4 0v8H14v-8z" /></svg></button>
                </span>
              )}
            </div>
          )
        })}
        {kind === 'load' && slots && slots.length === 0 && <p className="wp-muted">No saved states yet.</p>}
      </div>
      <div className="wp-row wp-wrap wp-slots-foot">
        <button type="button" className="wp-btn" onClick={() => { setManage((m) => !m); setRenaming(-1) }} aria-pressed={manage}>{manage ? 'Done' : 'Rename, download or delete…'}</button>
        {nextFree > 0 && <button type="button" className="wp-btn" onClick={() => void importTo(nextFree)}>Import a state file…</button>}
        <span className="wp-grow" />
        <button type="button" className="wp-btn" onClick={() => onDone(false)}>Back</button>
      </div>
    </>
  )
}
