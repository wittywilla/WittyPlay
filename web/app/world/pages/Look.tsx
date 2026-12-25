// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How it looks: each choice is seen at once, in a small world beside the choices and in the real one behind them.
import type { CSSProperties } from 'react'
import { Shell } from '../art'
import { Icon } from '../icons'
import { Btn, Head, OnOff, Pick, useAsk, usePicture, useWorld, type Game, type HomeData } from '../kit'
import { ACCENTS, readable, START, themeOf, THEMES, tokens, useLook, type Look as Choice } from '../look'
import { blip } from '../sounds'
import { ask as askFirst } from '../../host/ui/Overlay'

function Small({ g }: { g?: Game }) {
  const w = useWorld()
  const [src] = usePicture(g?.id, 'poster', 480)
  const c = w.consoleOf(g?.console)
  return <Shell console={g?.console || 'snes'} media={c?.media ?? 'cart'} style={w.look.pictures} mark={g?.title} src={src} short={c?.short ?? ''} />
}

export function Look() {
  const w = useWorld()
  const [look, set] = useLook()
  const { data } = useAsk<HomeData>('/games/home')
  const seen = new Set<string>()
  const some = [...(data?.recent ?? [])].sort((a, b) => Number(/Utility|Demo/.test(String(a.genres))) - Number(/Utility|Demo/.test(String(b.genres)))).filter((g) => { const k = g.console || ''; if (seen.has(k)) return false; seen.add(k); return true }).slice(0, 5)
  const t = themeOf(look.theme)
  const changed = JSON.stringify(look) !== JSON.stringify(START)
  const reset = async () => { if (await askFirst({ title: 'Reset the look?', body: 'The theme, pictures, sizes and letters go back to the first ones. Your games and saves stay as they are.', confirm: 'Put it back' })) set(null) }
  return (
    <>
      <Head title="How it looks" sub="Yours alone, on every device you sign in to"><Btn id="reset" icon="undo" disabled={!changed} onClick={() => void reset()}>Reset the look</Btn></Head>
      <div className="w-lookpage">
        <div className="w-choices">
          <section className="w-panel" data-block><header><h2>Theme</h2></header><div className="w-themes" role="group" aria-label="Theme">{THEMES.map((x) => (
            <button key={x.id} type="button" aria-pressed={x.id === look.theme} data-first={x.id === look.theme || undefined} data-key={'t' + x.id} data-scene={x.scene} style={tokens({ ...look, theme: x.id, accent: '' }) as CSSProperties} onClick={() => set({ theme: x.id, accent: '' })}>
              <span className="w-theme-art" aria-hidden="true"><i /><i /><i /><u /></span><b>{x.name}</b><small>{x.about}</small>{x.id === look.theme && <Icon name="check" />}</button>))}</div></section>
          <section className="w-panel" data-block><header><h2>Color for buttons</h2></header><div className="w-accents" role="group" aria-label="Color for buttons">
            <button type="button" aria-pressed={!look.accent} data-key="a0" style={{ '--c': t.accent } as CSSProperties} onClick={() => set({ accent: '' })}><i />The theme’s</button>
            {ACCENTS.map((a, n) => <button key={a} type="button" aria-pressed={look.accent === a} data-key={a} aria-label={['Mint', 'Blue', 'Violet', 'Pink', 'Orange', 'Yellow', 'Green'][n]} style={{ '--c': readable(a, t) } as CSSProperties} onClick={() => set({ accent: a })}><i /></button>)}</div></section>
          <section className="w-panel w-picks" data-block><header><h2>Background and pictures</h2></header>
            <Pick label="Background" value={look.background} options={[{ value: 'still', label: 'Still' }, { value: 'moving', label: 'Moving' }, { value: 'game', label: 'The game’s colors' }]} onChange={(background: Choice['background']) => set({ background })} />
            <Pick label="Games stand in" value={look.pictures} options={[{ value: 'case', label: 'Their cartridge' }, { value: 'box', label: 'A box' }, { value: 'plain', label: 'Just the picture' }]} onChange={(pictures: Choice['pictures']) => set({ pictures })} />
            <Pick label="Many games as" value={look.layout} options={[{ value: 'flow', label: 'Cover flow' }, { value: 'shelf', label: 'Shelf' }, { value: 'spines', label: 'Spines' }, { value: 'grid', label: 'Grid' }, { value: 'list', label: 'List' }]} onChange={(layout: Choice['layout']) => set({ layout })} />
            <Pick label="Size" value={look.size} options={[{ value: 's', label: 'Small' }, { value: 'm', label: 'Medium' }, { value: 'l', label: 'Large' }]} onChange={(size: Choice['size']) => set({ size })} />
          </section>
          <section className="w-panel w-picks" data-block><header><h2>Letters and sound</h2></header>
            <Pick label="Letters" value={look.type} options={[{ value: 'round', label: 'Round' }, { value: 'plain', label: 'Plain' }, { value: 'block', label: 'Block' }]} onChange={(type: Choice['type']) => set({ type })} />
            <OnOff label="Menu sounds" help="A soft tick as you move and choose" on={look.sounds} onChange={(sounds) => { set({ sounds }); if (sounds) blip('ok') }} />
          </section>
        </div>
        <aside className="w-preview" aria-label="How it will look"><div className="w-mini" data-scene={t.scene} aria-hidden="true">
          <div className="w-mini-top"><span className="w-face">{[...w.name][0]?.toUpperCase()}</span><b>{w.name}</b></div>
          <div className="w-mini-hero"><Small g={some[0]} /><div><b dir="auto">{some[0]?.title ?? 'A game'}</b><small>{w.consoleOf(some[0]?.console)?.name}</small><span className="w-btn main"><Icon name="play" /><span>Continue</span></span></div></div>
          <div className={`w-mini-row ${look.layout}`} data-size={look.size}>{some.slice(0, 4).map((g) => <span key={g.id}><Small g={g} /><small>{g.title}</small></span>)}</div>
        </div><p className="w-soft">Changes save by themselves.</p></aside>
      </div>
    </>
  )
}
