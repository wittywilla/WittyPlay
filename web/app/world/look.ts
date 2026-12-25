// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How the world looks for this person: a theme and a handful of choices, kept by the host (so they follow the person to
// every device) and put on the page as the design tokens base.css already reads. The player's menus take the same look.
import { useEffect, useSyncExternalStore } from 'react'
import { host, why } from '../bridge'
import { toast } from '../host/state'
import { getUserPref, setUserPref, useUserPref } from '../host/ui/userPrefs'
import list from './themes.json'

export type Theme = (typeof list.themes)[number]
export type Look = {
  theme: string; accent: string; background: 'still' | 'moving' | 'game'; pictures: 'case' | 'box' | 'plain'
  layout: 'flow' | 'shelf' | 'spines' | 'grid' | 'list'; size: 's' | 'm' | 'l'; type: 'round' | 'plain' | 'block'; sounds: boolean
}
export const THEMES: Theme[] = list.themes
export const ACCENTS: string[] = list.accents
export const START = list.start as Look
export const LOOK_KEY = 'world'

// The theme, its accent and its background are settings of the module that each person sets for themselves, because
// apps that draw the world without this view read them there. What only this view draws is a choice of its own.
type Shared = Pick<Look, 'theme' | 'accent' | 'background'>
const SHARED = ['theme', 'accent', 'background'] as const
let shared: Shared = { theme: START.theme, accent: START.accent, background: START.background }
let saving = 0
const heard = new Set<() => void>()
const share = (next: Shared) => { if (SHARED.some((k) => next[k] !== shared[k])) { shared = next; heard.forEach((l) => l()) } }
const sharedOf = (values: Record<string, unknown>): Shared => {
  const of = (k: string, or: string) => (typeof values['world.' + k] === 'string' ? (values['world.' + k] as string) : or)
  return { theme: of('theme', START.theme), accent: of('accent', START.accent), background: of('background', START.background) as Look['background'] }
}

/** Reads the person's look before anything is drawn, and hears when they change it somewhere else. */
export async function openLook() {
  host().on('settings', (m: { values: Record<string, unknown> }) => { if (!saving) share(sharedOf(m.values)) })
  share(sharedOf((await host().settings.get()).values))
}

async function keepShared(next: Shared) {
  share(next)
  saving++
  try { await host().settings.save(Object.fromEntries(SHARED.map((k) => ['world.' + k, next[k]]))) }
  catch (e) { toast(`That choice is kept for this visit only: ${why(e)}`) }
  finally { saving-- }
}

const clean = (v: unknown): Look => ({ ...START, ...(v && typeof v === 'object' ? (v as Partial<Look>) : {}), ...shared })
export const lookNow = (): Look => clean(getUserPref<unknown>(LOOK_KEY, null))
export const themeOf = (id: string): Theme => THEMES.find((t) => t.id === id) ?? THEMES[0]

export function useLook(): [Look, (change: Partial<Look> | null) => void] {
  const [kept] = useUserPref<unknown>(LOOK_KEY, null)
  useSyncExternalStore((l) => { heard.add(l); return () => { heard.delete(l) } }, () => shared)
  return [clean(kept), (change) => {
    const { theme, accent, background, ...own } = { ...(change === null ? START : lookNow()), ...change }
    if (theme !== shared.theme || accent !== shared.accent || background !== shared.background) void keepShared({ theme, accent, background })
    void setUserPref(LOOK_KEY, change === null ? null : own)
  }]
}

const channel = (v: number) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4 }
const light = (hex: string) => { const n = parseInt(hex.slice(1, 7), 16); return 0.2126 * channel(n >> 16) + 0.7152 * channel((n >> 8) & 255) + 0.0722 * channel(n & 255) }
export const contrast = (a: string, b: string) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05) }
const mix = (a: string, b: string, t: number) => {
  const p = parseInt(a.slice(1, 7), 16), q = parseInt(b.slice(1, 7), 16)
  return '#' + [16, 8, 0].map((s) => Math.round(((p >> s) & 255) * (1 - t) + ((q >> s) & 255) * t).toString(16).padStart(2, '0')).join('')
}
/** An accent a person picked, moved towards the text's colour until it can be read on this theme (WCAG AA). */
export function readable(accent: string, t: Theme): string {
  let c = accent
  for (let i = 1; i <= 10 && contrast(c, t.surfaceRaised) < 4.5; i++) c = mix(accent, t.text, i / 10)
  return c
}

const FONTS: Record<Look['type'], string> = {
  round: 'ui-rounded, "Segoe UI Variable Text", system-ui, var(--font-intl), sans-serif',
  plain: 'system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, var(--font-intl), sans-serif',
  block: 'ui-monospace, "Cascadia Mono", SFMono-Regular, Menlo, Consolas, var(--font-intl), monospace',
}

/** The tokens of a look, as CSS variables: for the whole page, or for the small world of the preview. */
export function tokens(l: Look): Record<string, string> {
  const t = themeOf(l.theme)
  const accent = l.accent ? readable(l.accent, t) : t.accent
  const onAccent = l.accent ? (contrast(accent, '#0a0f18') >= contrast(accent, '#ffffff') ? '#0a0f18' : '#ffffff') : t.onAccent
  return {
    '--surface': t.surface, '--surface-raised': t.surfaceRaised, '--field': t.field, '--text': t.text, '--text-muted': t.textMuted,
    '--bg': t.surface, '--bg-2': t.surfaceRaised, '--bg-3': t.field, '--fg': t.text, '--fg-2': t.textMuted,
    '--accent': accent, '--on-accent': onAccent, '--accent-fg': onAccent, '--accent-text': accent, '--border': t.border, '--danger': t.danger, '--ok': t.ok, '--warn': t.warn,
    '--focus': t.focus, '--radius': `${t.radius}px`, '--font': FONTS[l.type],
    '--glow-1': t.glows[0], '--glow-2': t.glows[1], '--glow-3': t.glows[2],
  }
}

export function applyLook(l: Look) {
  const root = document.documentElement
  for (const [k, v] of Object.entries(tokens(l))) root.style.setProperty(k, v)
  root.style.colorScheme = themeOf(l.theme).mode
  Object.assign(root.dataset, { mode: themeOf(l.theme).mode, world: l.theme, scene: themeOf(l.theme).scene, size: l.size, type: l.type, background: l.background })
}

/** Keeps the page in the person's look, also when the app around it changes its own. */
export function useAppliedLook() {
  const [look] = useLook()
  const key = JSON.stringify(look)
  useEffect(() => { applyLook(look) }, [key]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => host().on('theme.changed', () => { applyLook(lookNow()) }) as (() => void) | undefined, [])
  return look
}

export const still = () => window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false
