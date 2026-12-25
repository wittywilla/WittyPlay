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

type Form = 'front' | 'wedge' | 'card' | 'top' | 'wood' | 'brick' | 'slab' | 'fold' | 'lid' | 'tray' | 'tower' | 'visor' | 'hybrid' | 'cabinet' | 'desk'
const FORMS: Record<string, Form> = {
  nes: 'front', snes: 'top', md: 'top', n64: 'top', sms: 'wedge', pce: 'card', a2600: 'wood', a7800: 'wood', gb: 'brick', ngp: 'slab', ws: 'slab', gba: 'slab', gg: 'slab', lynx: 'slab', psp: 'slab',
  nds: 'fold', '3ds': 'fold', ps1: 'lid', dc: 'lid', gc: 'lid', ps2: 'tray', ps3: 'tray', xbox: 'tray', wii: 'tower', wiiu: 'tray', vb: 'visor', switch: 'hybrid', switch2: 'hybrid',
}
export function formOf(c: Pick<GameConsole, 'id' | 'media'> & Partial<GameConsole>): Form {
  if (FORMS[c.id]) return FORMS[c.id]
  if (/arcade|mame|fbneo|cps|neogeo/i.test(c.id + c.name)) return 'cabinet'
  if (/dos|amiga|c64|computer|spectrum|msx|pc/i.test(c.id + c.name)) return 'desk'
  return c.media === 'disc' ? 'lid' : c.media === 'pocket' ? ((c.capabilities?.screens?.count ?? 1) > 1 ? 'fold' : 'slab') : 'top'
}

// Shades of the machine's colour: its body, its light top, its dark front, and what is nearly black.
const B = 'var(--b)', L = 'var(--l)', D = 'var(--d)', K = 'var(--k)', G = 'var(--g)', W = 'var(--w)'
const Cross = ({ x, y, s }: { x: number; y: number; s: number }) => <path fill={K} d={`M${x - s} ${y - s * 3}h${s * 2}v${s * 2}h${s * 2}v${s * 2}h${-s * 2}v${s * 2}h${-s * 2}v${-s * 2}h${-s * 2}v${-s * 2}h${s * 2}z`} />
const Screen = ({ x, y, w, h, r = 4 }: { x: number; y: number; w: number; h: number; r?: number }) => (
  <g><rect x={x} y={y} width={w} height={h} rx={r} fill={G} /><path fill={W} opacity=".22" d={`M${x + 4} ${y + h - 4}V${y + 4}h${w * 0.5}z`} />
    <rect x={x + w * 0.16} y={y + h * 0.62} width={w * 0.3} height={h * 0.11} rx="1.5" fill={W} opacity=".75" /><rect x={x + w * 0.56} y={y + h * 0.44} width={w * 0.24} height={h * 0.11} rx="1.5" fill={W} opacity=".55" /><rect x={x + w * 0.3} y={y + h * 0.36} width={h * 0.13} height={h * 0.13} rx="1" fill={W} /></g>
)
const Pad = ({ x, y, k = 1, four }: { x: number; y: number; k?: number; four?: boolean }) => (
  <g transform={`translate(${x} ${y}) scale(${k})`}>
    <ellipse cx="38" cy="33" rx="42" ry="6" fill="#000" opacity=".2" />
    <rect x="0" y="0" width="76" height="32" rx="14" fill={L} /><rect x="0" y="22" width="76" height="10" rx="5" fill={B} opacity=".55" /><Cross x={17} y={16} s={3} />
    <rect x="31" y="17" width="6" height="3" rx="1.5" fill={K} /><rect x="40" y="17" width="6" height="3" rx="1.5" fill={K} />
    {four ? <><circle cx="60" cy="9" r="3" fill={K} /><circle cx="60" cy="23" r="3" fill={K} /><circle cx="53" cy="16" r="3" fill={K} /><circle cx="67" cy="16" r="3" fill={K} /></> : <><circle cx="55" cy="18" r="4.6" fill={K} /><circle cx="67" cy="14" r="4.6" fill={K} /></>}
  </g>
)

const FORM: Record<Form, ReactNode> = {
  front: <>
    <path fill={L} d="M46 44h148l12 26H34z" /><rect x="34" y="70" width="172" height="46" rx="6" fill={B} /><rect x="34" y="96" width="172" height="20" rx="6" fill={D} />
    <rect x="50" y="77" width="90" height="15" rx="3" fill={K} /><rect x="50" y="77" width="90" height="4" rx="2" fill={W} opacity=".18" /><circle cx="158" cy="84" r="3.4" fill={W} /><rect x="168" y="80" width="26" height="8" rx="4" fill={L} />
    <rect x="54" y="102" width="20" height="7" rx="3.5" fill={K} /><rect x="80" y="102" width="20" height="7" rx="3.5" fill={K} />{[0, 1, 2, 3].map((n) => <rect key={n} x={70 + n * 28} y="51" width="16" height="4" rx="2" fill={B} opacity=".6" />)}
    <Pad x={124} y={114} k={1.05} /></>,
  wedge: <>
    <path fill={L} d="M56 36h128l22 40H34z" /><path fill={K} d="M120 40h52l10 20h-60z" /><rect x="126" y="24" width="42" height="24" rx="3" fill={D} /><rect x="131" y="28" width="32" height="13" rx="2" fill={W} opacity=".85" /><path stroke={B} strokeWidth="3" d="M62 46h46M59 54h50M56 62h52" opacity=".75" />
    <path fill={B} d="M34 76h172l-6 36q-1 6-8 6H48q-7 0-8-6z" /><path fill={D} d="M37 98h166l-3 14q-1 6-8 6H48q-7 0-8-6z" /><rect x="50" y="84" width="54" height="7" rx="3.5" fill={K} /><circle cx="116" cy="87.5" r="3.4" fill={W} /><path stroke={L} strokeWidth="3" strokeLinecap="round" d="M148 87h40" /><Pad x={124} y={114} k={1.05} /></>,
  card: <>
    <path fill={L} d="M70 34h100l14 34H56z" /><path stroke={B} strokeWidth="2.4" opacity=".6" d="M78 42h84M75 50h90M72 58h96" /><rect x="52" y="68" width="136" height="48" rx="7" fill={B} /><path fill={D} d="M52 96h136v13q0 7-7 7H59q-7 0-7-7z" /><rect x="84" y="82" width="72" height="8" rx="3" fill={K} />
    <path fill={W} d="M92 86h56v26H92z" /><path fill={L} d="M92 86h56v8H92z" /><rect x="98" y="98" width="30" height="4" rx="2" fill={B} /><rect x="98" y="105" width="42" height="3" rx="1.5" fill={B} opacity=".5" /><circle cx="64" cy="82" r="3.4" fill={W} /><rect x="166" y="80" width="14" height="6" rx="3" fill={K} /><Pad x={132} y={116} k={1} /></>,
  top: <>
    <rect x="88" y="22" width="64" height="38" rx="5" fill={K} /><rect x="96" y="29" width="48" height="22" rx="3" fill={W} opacity=".85" /><rect x="100" y="33" width="24" height="4" rx="2" fill={B} /><rect x="100" y="41" width="34" height="4" rx="2" fill={B} opacity=".5" />
    <path fill={L} d="M58 54h124q8 0 11 9l9 25H38l9-25q3-9 11-9z" /><rect x="80" y="54" width="80" height="8" rx="4" fill={K} /><rect x="34" y="86" width="172" height="34" rx="10" fill={B} /><rect x="34" y="104" width="172" height="16" rx="8" fill={D} />
    <circle cx="62" cy="74" r="6" fill={D} /><circle cx="178" cy="74" r="6" fill={D} /><circle cx="52" cy="96" r="3" fill={W} /><rect x="70" y="106" width="16" height="7" rx="3.5" fill={K} /><rect x="92" y="106" width="16" height="7" rx="3.5" fill={K} /><Pad x={124} y={114} k={1.05} four /></>,
  wood: <>
    <path fill={K} d="M52 40h136l16 40H36z" /><rect x="96" y="30" width="48" height="26" rx="3" fill={L} /><rect x="102" y="35" width="36" height="12" rx="2" fill={W} opacity=".85" />{[0, 1, 2, 3, 4].map((n) => <path key={n} stroke={B} strokeWidth="2.4" opacity=".55" d={`M${58 - n * 3} ${60 + n * 4}h${124 + n * 6}`} />)}
    <rect x="34" y="80" width="172" height="34" rx="5" fill={B} />{[0, 1, 2].map((n) => <path key={n} fill="none" stroke={D} strokeWidth="1.6" opacity=".6" d={`M38 ${88 + n * 8}q44 ${n % 2 ? 6 : -5} 84 0t80 0`} />)}
    <g transform="translate(150 100)"><ellipse cx="26" cy="46" rx="34" ry="6" fill="#000" opacity=".22" /><rect x="0" y="22" width="52" height="22" rx="6" fill={K} /><path stroke={L} strokeWidth="7" strokeLinecap="round" d="M28 24V-2" /><circle cx="28" cy="-6" r="9" fill={B} /><circle cx="25" cy="-9" r="3" fill={W} opacity=".5" /><circle cx="9" cy="29" r="4" fill={B} /></g></>,
  brick: <>
    <path fill={D} d="M78 14h84q8 0 8 8v104q0 22-22 22H78q-8 0-8-8V22q0-8 8-8z" /><path fill={B} d="M76 10h84q8 0 8 8v104q0 22-22 22H76q-8 0-8-8V18q0-8 8-8z" /><path fill={W} opacity=".25" d="M76 10h84q8 0 8 8v2H68v-2q0-8 8-8z" />
    <rect x="77" y="24" width="82" height="58" rx="6" fill={K} /><Screen x={90} y={31} w={56} h={44} r={2} /><circle cx="83" cy="48" r="2.4" fill="#ff6a5c" /><Cross x={90} y={108} s={4.6} />
    <circle cx="130" cy="112" r="7" fill={K} /><circle cx="149" cy="103" r="7" fill={K} /><rect x="99" y="128" width="13" height="4" rx="2" fill={D} transform="rotate(-22 105 130)" /><rect x="116" y="128" width="13" height="4" rx="2" fill={D} transform="rotate(-22 122 130)" />{[0, 1, 2].map((n) => <path key={n} stroke={D} strokeWidth="2.6" strokeLinecap="round" d={`M${143 + n * 6} 134l6-9`} />)}</>,
  slab: <>
    <path fill={D} d="M52 48q28-10 68-10t68 10q26 4 26 40t-22 40q-32 8-72 8t-72-8q-22-4-22-40t26-40z" /><path fill={B} d="M52 42q28-10 68-10t68 10q26 4 26 40t-22 40q-32 8-72 8t-72-8q-22-4-22-40t26-40z" /><path fill="none" stroke={W} strokeOpacity=".35" strokeWidth="2.5" d="M46 47q32-12 74-12t74 12" />
    <rect x="72" y="44" width="96" height="74" rx="8" fill={K} /><Screen x={80} y={52} w={80} h={56} r={3} /><Cross x={50} y={78} s={4.4} /><circle cx="184" cy="88" r="6.5" fill={K} /><circle cx="198" cy="74" r="6.5" fill={K} /><rect x="42" y="100" width="14" height="4" rx="2" fill={D} /><rect x="42" y="108" width="14" height="4" rx="2" fill={D} /></>,
  fold: <>
    <rect x="58" y="10" width="124" height="68" rx="9" fill={B} /><rect x="58" y="10" width="124" height="6" rx="3" fill={W} opacity=".25" /><rect x="76" y="17" width="88" height="54" rx="5" fill={K} /><Screen x={82} y={22} w={76} h={44} r={2} />
    <rect x="66" y="76" width="108" height="8" rx="4" fill={D} /><path fill={D} d="M58 84h124v54q0 9-9 9H67q-9 0-9-9z" /><path fill={B} d="M58 82h124v52q0 9-9 9H67q-9 0-9-9z" /><rect x="88" y="88" width="64" height="48" rx="4" fill={K} /><rect x="93" y="92" width="54" height="40" rx="2" fill={G} /><circle cx="106" cy="104" r="5" fill={W} opacity=".8" /><rect x="118" y="112" width="20" height="5" rx="2.5" fill={W} opacity=".6" />
    <Cross x={73} y={108} s={3.4} />{[[167, 99], [167, 117], [158, 108], [176, 108]].map(([x, y]) => <circle key={`${x}${y}`} cx={x} cy={y} r="3.6" fill={K} />)}</>,
  lid: <>
    <path fill={L} d="M60 40h120q8 0 11 8l13 36H36l13-36q3-8 11-8z" /><ellipse cx="120" cy="62" rx="52" ry="19" fill={B} /><ellipse cx="120" cy="60" rx="46" ry="16" fill={L} /><ellipse cx="120" cy="60" rx="46" ry="16" fill="none" stroke={D} strokeWidth="1.6" opacity=".6" /><ellipse cx="120" cy="60" rx="11" ry="4" fill={B} />
    <circle cx="56" cy="74" r="5" fill={D} /><circle cx="184" cy="74" r="5" fill={D} /><rect x="34" y="82" width="172" height="34" rx="8" fill={B} /><rect x="34" y="102" width="172" height="14" rx="7" fill={D} /><rect x="50" y="90" width="34" height="8" rx="4" fill={K} /><rect x="92" y="90" width="34" height="8" rx="4" fill={K} /><circle cx="194" cy="93" r="3" fill={W} /><Pad x={124} y={112} k={1.05} four /></>,
  tray: <>
    <path fill={L} d="M52 50h136l18 20H34z" /><rect x="34" y="70" width="172" height="44" rx="5" fill={B} /><rect x="34" y="94" width="172" height="20" rx="5" fill={D} /><rect x="46" y="78" width="92" height="6" rx="3" fill={K} /><path fill={W} opacity=".85" d="M58 84h68l6 5q-40 10-80 0z" /><circle cx="154" cy="81" r="3.4" fill={W} /><rect x="164" y="78" width="30" height="6" rx="3" fill={L} />
    {[0, 1, 2, 3].map((n) => <rect key={n} x={48 + n * 22} y="100" width="15" height="7" rx="3" fill={K} />)}{[0, 1, 2, 3, 4].map((n) => <path key={n} stroke={B} strokeWidth="2" opacity=".6" d={`M${66 + n * 22} 54l-${5 - n * 2} 12`} />)}<Pad x={124} y={110} k={1.05} four /></>,
  tower: <>
    <path fill={D} d="M132 16l18 8v112l-18 10z" /><rect x="84" y="16" width="50" height="124" rx="6" fill={L} /><rect x="84" y="16" width="12" height="124" rx="6" fill={W} opacity=".45" /><rect x="116" y="30" width="6" height="74" rx="3" fill={K} /><path stroke={B} strokeWidth="3" d="M116 30v74" opacity=".9" /><circle cx="105" cy="120" r="5" fill={B} />
    <path fill={B} d="M72 138h74l12 12H60z" /><g transform="rotate(12 188 90)"><rect x="176" y="34" width="24" height="106" rx="8" fill={W} /><rect x="176" y="34" width="24" height="106" rx="8" fill={B} opacity=".22" /><Cross x={188} y={54} s={2.8} /><circle cx="188" cy="76" r="6" fill={B} /><circle cx="188" cy="104" r="4" fill={K} /><circle cx="188" cy="118" r="4" fill={K} /></g></>,
  visor: <>
    <path fill={D} d="M50 38h140q12 0 14 12l4 36q2 14-12 14H44q-14 0-12-14l4-36q2-12 14-12z" /><path fill={B} d="M50 32h140q12 0 14 12l4 34q2 14-12 14H44q-14 0-12-14l4-34q2-12 14-12z" /><path fill={W} opacity=".28" d="M50 32h140q7 0 11 5H39q4-5 11-5z" />
    <path fill={K} d="M62 48h48q8 0 8 8v12q0 10-10 10H64q-12 0-12-12v-8q0-10 10-10zM130 48h48q10 0 10 10v8q0 12-12 12h-44q-10 0-10-10V56q0-8 8-8z" /><rect x="66" y="56" width="38" height="12" rx="4" fill={G} /><rect x="136" y="56" width="38" height="12" rx="4" fill={G} />
    <path stroke={K} strokeWidth="8" strokeLinecap="round" fill="none" d="M120 94v18M120 112l-30 34M120 112l30 34" /></>,
  hybrid: <>
    <rect x="66" y="38" width="108" height="82" rx="6" fill={K} /><Screen x={73} y={45} w={94} h={66} r={3} /><path fill={B} d="M66 34v90H48q-18 0-18-18V52q0-18 18-18z" /><path fill={L} d="M174 34v90h18q18 0 18-18V52q0-18-18-18z" /><circle cx="48" cy="58" r="8.5" fill={K} /><circle cx="48" cy="56" r="5" fill={B} />
    {[[48, 82], [48, 98], [40, 90], [56, 90]].map(([x, y]) => <circle key={`${x}${y}`} cx={x} cy={y} r="3.5" fill={K} />)}{[[192, 50], [192, 66], [184, 58], [200, 58]].map(([x, y]) => <circle key={`${x}${y}`} cx={x} cy={y} r="3.5" fill={K} />)}<circle cx="192" cy="90" r="8.5" fill={K} /><circle cx="192" cy="88" r="5" fill={L} /><path fill={D} d="M92 120h56l8 14H84z" /></>,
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
/** Up to two first letters of a name's words. */
const initials = (name: string) => name.split(/\s+/).map((w) => [...w].find((c) => /[\p{L}\p{N}]/u.test(c)) ?? '').filter(Boolean).slice(0, 2).join('').toUpperCase()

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
          {src && bad !== src ? <img src={src} alt="" draggable={false} decoding="async" onLoad={(e) => { const i = e.currentTarget; if (i.naturalWidth > i.naturalHeight * 0.95) setLand(src) }} onError={() => setBad(src)} /> : <span className="w-label-drawn">{mark && <i aria-hidden="true">{initials(mark)}</i>}<b>{short}</b></span>}
        </span>
      </span>
    </span>
  )
}
