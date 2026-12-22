// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useState } from 'react'
import { api } from '../api'
import { useBinaryUrl } from '../../pictures'

// The logo service: a studio, console, game studio or platform, as its logo if this server has one and otherwise as its name.
// Lookups made in the same moment are sent as one request, so a row of cards costs one. The picture itself is a module route
// (`/logos/{id}/image`): a view has no address to give an <img>, so it takes the bytes through useLogoImage.

export type LogoKind = 'studio' | 'network' | 'console' | 'gamestudio' | 'platform'
export type LogoInfo = {
  id?: number; kind: LogoKind; name: string; status: 'pending' | 'found' | 'none' | 'text'; has: boolean; version: number; opaque: boolean
  source?: string; sourceUrl?: string; license?: string; licenseUrl?: string; credit?: string
}

const known = new Map<string, Promise<LogoInfo>>()
let waiting: { key: string; kind: LogoKind; name: string; done: (l: LogoInfo) => void }[] = []
let timer = 0

const keyOf = (kind: string, name: string) => kind + '|' + name.trim().toLowerCase()
const none = (kind: LogoKind, name: string): LogoInfo => ({ kind, name, status: 'none', has: false, version: 0, opaque: false })

function send() {
  timer = 0
  const batch = waiting.splice(0, 200)
  if (waiting.length) timer = window.setTimeout(send, 0)
  api.post<{ logos: LogoInfo[] }>('/logos/lookup', { logos: batch.map((b) => ({ kind: b.kind, name: b.name })) })
    .then((r) => {
      const byKey = new Map(r.logos.map((l) => [keyOf(l.kind, l.name), l]))
      for (const b of batch) b.done(byKey.get(b.key) || none(b.kind, b.name))
    })
    .catch(() => {
      for (const b of batch) { known.delete(b.key); b.done(none(b.kind, b.name)) }
    })
}

/** What's known about a name. Answers are kept until forgetLogos is called. */
export function lookupLogo(kind: LogoKind, name: string): Promise<LogoInfo> {
  const key = keyOf(kind, name)
  let p = known.get(key)
  if (!p) {
    p = new Promise((done) => {
      waiting.push({ key, kind, name, done })
      if (!timer) timer = window.setTimeout(send, 20)
    })
    known.set(key, p)
  }
  return p
}

const CHANGED = 'wittyplay-logos-changed'
/** After changing one, or after agreeing to downloads. Whatever is on the screen asks again. */
export function forgetLogos() { known.clear(); window.dispatchEvent(new Event(CHANGED)) }

export function useLogo(kind: LogoKind, name: string): LogoInfo | null {
  const [info, setInfo] = useState<LogoInfo | null>(null)
  useEffect(() => {
    let on = true
    const ask = () => { if (name.trim()) lookupLogo(kind, name).then((l) => { if (on) setInfo(l) }) }
    setInfo(null)
    ask()
    window.addEventListener(CHANGED, ask)
    return () => { on = false; window.removeEventListener(CHANGED, ask) }
  }, [kind, name])
  return info
}

/**
 * The module route that answers a logo's picture, as an old route path. NOT an address an <img> can load in a view: pass it to
 * binaryUrl (../api), or use useLogoImage. (A page-porter replaces each logoImageUrl in an <img src> with useLogoImage.)
 */
export const logoImageUrl = (l: Pick<LogoInfo, 'id' | 'version'>, variant: 'white' | 'dark' | 'original') =>
  `/logos/${l.id}/image?variant=${variant}&v=${l.version}`

/** A logo's picture as an address a view may load ('' until it has arrived). */
export const useLogoImage = (l: Pick<LogoInfo, 'id' | 'version'> | null | undefined, variant: 'white' | 'dark' | 'original') =>
  useBinaryUrl(l?.id ? logoImageUrl(l, variant) : null, l?.version)

/** Which variant reads on this theme: the page's background decides. */
export function logoVariant(): 'white' | 'dark' {
  const bg = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim()
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(bg)
  if (!m) return 'white'
  const [r, g, b] = m.slice(1, 4).map((x) => parseInt(x, 16))
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 140 ? 'dark' : 'white'
}

export default function BrandLogo({ kind, name, on, className, label = true }: { kind: LogoKind; name: string; on?: 'dark' | 'light'; className?: string; label?: boolean }) {
  const info = useLogo(kind, name)
  const variant = info?.opaque ? 'original' : on === 'dark' ? 'white' : on === 'light' ? 'dark' : logoVariant()
  const src = useLogoImage(info, variant)
  const cls = 'brand-logo' + (className ? ' ' + className : '')
  if (!info?.has || !src) return <span className={cls + ' brand-logo-text'}>{name}</span>
  return <img className={cls + (info.opaque ? ' brand-logo-plate' : '')} src={src} alt={label ? name : ''} loading="lazy" />
}
