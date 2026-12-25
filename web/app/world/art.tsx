// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The world's own drawings: a machine for each kind of console, and the cartridge, disc or box a game stands in. They are
// made up here from plain shapes, one form for each kind of machine and a colour of our own for each console: no
// maker's logo, and no product drawn after.
import { useState, type CSSProperties, type ReactNode } from 'react'
import type { GameConsole } from '../gameTypes'
import type { Look } from './look'

export const HUES: Record<string, string> = {
  nes: '#e8584f', snes: '#8f7cf2', gb: '#8fbd4a', gba: '#6f6cec', md: '#3591e6', sms: '#ee6a3e', gg: '#25aebd', ps1: '#8b98b4', pce: '#ee8f33', a2600: '#bd7e42', a7800: '#c65f43',
  lynx: '#dda32c', ws: '#38b69d', ngp: '#4f8ce9', vb: '#d6456a', n64: '#41ae61', nds: '#5fb4e4', '3ds': '#e4648f', ps2: '#5069d9', psp: '#64829a', dc: '#ef8146', gc: '#7b5ecc', wii: '#4ab7d9',
  wiiu: '#36a1c5', ps3: '#747d90', xbox: '#5cb444', switch: '#ef5f5a', switch2: '#e2694f', pc: '#4f9ed8',
}
/** A console's colour: ours, or one made from its name for a console an administrator added. */
export const hue = (id: string) => HUES[id] ?? `hsl(${[...id].reduce((n, c) => (n * 31 + c.charCodeAt(0)) % 360, 7)} 55% 55%)`

// Machines of our own design, one for each way of playing: none follows the shape of anyone's hardware.
type Form = 'home' | 'disc' | 'pocket' | 'wide' | 'twin' | 'cabinet' | 'desk'
const HANDHELD: Record<string, Form> = { gb: 'pocket', nds: 'twin', '3ds': 'twin', gba: 'wide', gg: 'wide', lynx: 'wide', psp: 'wide', ngp: 'pocket', ws: 'wide' }
export function formOf(c: Pick<GameConsole, 'id' | 'media'> & Partial<GameConsole>): Form {
  if (HANDHELD[c.id]) return HANDHELD[c.id]
  if (/arcade|mame|fbneo|cps|neogeo/i.test(c.id + c.name)) return 'cabinet'
  if (/dos|amiga|c64|computer|spectrum|msx|pc/i.test(c.id + c.name)) return 'desk'
  if (c.media === 'pocket') return (c.capabilities?.screens?.count ?? 1) > 1 ? 'twin' : 'wide'
  return c.media === 'disc' ? 'disc' : 'home'
}

// Shades of the machine's colour: its body, its light top, its dark front, and what is nearly black.
const B = 'var(--b)', L = 'var(--l)', D = 'var(--d)', K = 'var(--k)', G = 'var(--g)', W = 'var(--w)'
const Screen = ({ x, y, w, h, r = 4 }: { x: number; y: number; w: number; h: number; r?: number }) => (
  <g><rect x={x} y={y} width={w} height={h} rx={r} fill={G} /><path fill={W} opacity=".22" d={`M${x + 4} ${y + h - 4}V${y + 4}h${w * 0.5}z`} />
    <rect x={x + w * 0.16} y={y + h * 0.62} width={w * 0.3} height={h * 0.11} rx="1.5" fill={W} opacity=".75" /><rect x={x + w * 0.56} y={y + h * 0.44} width={w * 0.24} height={h * 0.11} rx="1.5" fill={W} opacity=".55" /><rect x={x + w * 0.3} y={y + h * 0.36} width={h * 0.13} height={h * 0.13} rx="1" fill={W} /></g>
)
const Pad = ({ x, y }: { x: number; y: number }) => (
  <g transform={`translate(${x} ${y})`}>
    <ellipse cx="38" cy="34" rx="40" ry="6" fill="#000" opacity=".2" />
    <rect x="0" y="2" width="76" height="30" rx="15" fill={L} /><circle cx="18" cy="17" r="8" fill={K} /><circle cx="16" cy="15" r="3" fill={W} opacity=".35" />
    <circle cx="52" cy="17" r="5" fill={K} /><circle cx="64" cy="17" r="5" fill={K} />
  </g>
)
/** The two controls every handheld of ours has: a round stick and two buttons. */
const Controls = ({ stick, a, b }: { stick: [number, number]; a: [number, number]; b: [number, number] }) => (
  <g><circle cx={stick[0]} cy={stick[1]} r="9" fill={K} /><circle cx={stick[0] - 2} cy={stick[1] - 2} r="3" fill={W} opacity=".35" /><circle cx={a[0]} cy={a[1]} r="6" fill={K} /><circle cx={b[0]} cy={b[1]} r="6" fill={K} /></g>
)

const FORM: Record<Form, ReactNode> = {
  home: <>
    <rect x="94" y="30" width="52" height="48" rx="12" fill={L} /><rect x="104" y="40" width="32" height="16" rx="4" fill={W} opacity=".85" />
    <rect x="40" y="66" width="160" height="56" rx="26" fill={B} /><rect x="40" y="98" width="160" height="24" rx="12" fill={D} /><rect x="86" y="68" width="68" height="9" rx="4.5" fill={K} />
    <circle cx="66" cy="88" r="4" fill={W} /><rect x="80" y="85" width="34" height="6" rx="3" fill={K} />
    <Pad x={128} y={110} /></>,
  disc: <>
    <ellipse cx="112" cy="108" rx="82" ry="24" fill={D} /><ellipse cx="112" cy="96" rx="82" ry="26" fill={B} /><ellipse cx="112" cy="92" rx="66" ry="19" fill={L} />
    <ellipse cx="112" cy="90" rx="44" ry="12" fill={W} opacity=".8" /><ellipse cx="112" cy="90" rx="10" ry="3" fill={K} /><circle cx="56" cy="112" r="4" fill={W} />
    <Pad x={138} y={112} /></>,
  pocket: <>
    <rect x="80" y="18" width="84" height="128" rx="30" fill={D} /><rect x="76" y="12" width="84" height="128" rx="30" fill={B} />
    <Screen x={88} y={28} w={60} h={56} r={10} /><Controls stick={[101, 108]} a={[132, 114]} b={[144, 100]} /></>,
  wide: <>
    <rect x="36" y="48" width="172" height="84" rx="34" fill={D} /><rect x="34" y="40" width="172" height="84" rx="34" fill={B} />
    <Screen x={84} y={52} w={72} h={60} r={8} /><Controls stick={[60, 82]} a={[174, 92]} b={[186, 74]} /></>,
  twin: <>
    <rect x="66" y="12" width="112" height="136" rx="22" fill={D} /><rect x="62" y="8" width="112" height="136" rx="22" fill={B} />
    <Screen x={78} y={18} w={80} h={50} r={8} /><Screen x={86} y={74} w={64} h={42} r={6} /><Controls stick={[86, 130]} a={[134, 130]} b={[152, 130]} /></>,
  cabinet: <>
    <path fill={D} d="M150 10l22 10v126h-22z" /><path fill={B} d="M76 10h76v136H76z" /><rect x="80" y="14" width="68" height="16" rx="3" fill={W} /><rect x="88" y="19" width="52" height="6" rx="3" fill={L} /><path fill={K} d="M82 34h64v44H82z" /><Screen x={88} y={39} w={52} h={34} r={2} /><path fill={L} d="M72 84h84l6 16H66z" />
    <path stroke={K} strokeWidth="4" strokeLinecap="round" d="M90 94V84" /><circle cx="90" cy="81" r="5" fill="#ff6a5c" /><circle cx="122" cy="92" r="4" fill={K} /><circle cx="135" cy="92" r="4" fill={K} /><rect x="98" y="114" width="30" height="20" rx="3" fill={K} /><rect x="104" y="119" width="4" height="9" rx="1.5" fill={W} /><rect x="117" y="119" width="4" height="9" rx="1.5" fill={W} /></>,
  desk: <>
    <rect x="72" y="16" width="96" height="74" rx="8" fill={L} /><rect x="80" y="24" width="80" height="56" rx="5" fill={K} /><Screen x={85} y={28} w={70} h={48} r={3} /><path fill={B} d="M56 90h128v24H56z" /><rect x="68" y="98" width="42" height="5" rx="2.5" fill={K} /><rect x="142" y="97" width="28" height="7" rx="3" fill={D} /><path fill={L} d="M50 120h140l14 24H36z" />
    {[0, 1, 2].map((r) => [0, 1, 2, 3, 4, 5, 6, 7, 8].map((n) => <rect key={`${r}${n}`} x={56 + n * 14.6 - r * 2 + 2} y={124 + r * 6} width="10" height="4" rx="1.4" fill={D} />))}</>,
}

export const colours = (id: string): CSSProperties => ({ '--c': hue(id) }) as CSSProperties

export function ConsoleArt({ c, className }: { c: Pick<GameConsole, 'id' | 'media'> & Partial<GameConsole>; className?: string }) {
  return (
    <svg className={'w-machine' + (className ? ' ' + className : '')} style={colours(c.id)} viewBox="24 4 192 152" aria-hidden="true" focusable="false">
      <ellipse className="w-machine-shade" cx="120" cy="146" rx="88" ry="8" />
      {FORM[formOf(c)]}
    </svg>
  )
}

/** For a title with one very long word, smaller letters, so it isn't broken in the middle. */
export const longWord = (title: string) => (title.split(/\s+/).some((w) => w.length > 11) ? 'long' : undefined)

/** The shell a game stands in: cartridge, card, disc case or box, around its picture. */
export function Shell({ console: c, media, style, src, short, mark, tilt }: { console: string; media?: string; style: Look['pictures']; src: string; short: string; mark?: string; tilt?: boolean }) {
  // The server gives a picture it can't serve as an error: the drawn label is shown then.
  const [bad, setBad] = useState('')
  // Many covers lie on their side, and a screenshot always does: shown whole, never cut at both ends. The name is always written beside the art, so never on it.
  const [land, setLand] = useState('')
  const kind = style === 'plain' ? 'plain' : style === 'box' ? 'box' : media === 'disc' ? 'disc' : media === 'pocket' ? 'pocket' : 'cart'
  return (
    <span className={`w-shell ${kind}${tilt ? ' tilt' : ''}`} style={colours(c)}>
      {kind === 'disc' && <span className="w-disc" />}
      <span className="w-shell-body">
        {(kind === 'cart' || kind === 'pocket') && <span className="w-ridges" />}
        {(kind === 'disc' || kind === 'box') && <span className="w-spine"><span>{short}</span></span>}
        <span className={`w-label${src && land === src ? ' land' : ''}`}>
          {src && bad !== src ? <img src={src} alt="" draggable={false} decoding="async" onLoad={(e) => { const i = e.currentTarget; if (i.naturalWidth > i.naturalHeight * 0.95) setLand(src) }} onError={() => setBad(src)} /> : <span className="w-label-drawn"><b dir="auto" className={longWord(mark ?? '')}>{mark ?? short}</b><small>{mark ? short : ''}</small></span>}
        </span>
      </span>
    </span>
  )
}
