// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Pictures in a view: a game's picture comes from witty.image (an address that works ten minutes), and the module's own
// pictures (a save's thumbnail, a bezel, the background) from its routes (api.binaryUrl). Both are asked for, not
// built into a src, so a page uses these hooks where it once wrote posterUrl(item) or mediaUrl(path).
import { useEffect, useState } from 'react'
import { binaryUrl } from './api'
import { host } from './bridge'

export type PictureKind = 'poster' | 'backdrop' | 'thumbnail'

const cache = new Map<string, { at: number; url: Promise<string> }>()
const TTL = 9 * 60 * 1000

/** The address of an item's picture; asked again once the last is nearly ten minutes old. */
export function itemImage(item: number | string, kind: PictureKind = 'poster', width?: number): Promise<string> {
  const key = `${item}/${kind}/${width ?? ''}`
  const have = cache.get(key)
  if (have && Date.now() - have.at < TTL) return have.url
  const url = host().image(String(item), { kind, ...(width !== undefined && { width }) }).then((r: { url: string }) => r.url)
  url.catch(() => cache.delete(key))
  cache.set(key, { at: Date.now(), url })
  return url
}

/** An item's picture for an `<img src>`: '' until the address has come (or when the item has no picture). */
export function useItemImage(item: number | string | null | undefined, kind: PictureKind = 'poster', width?: number): string {
  const [url, setUrl] = useState('')
  useEffect(() => {
    let live = true
    setUrl('')
    if (item === null || item === undefined || item === '' || item === 0) return
    itemImage(item, kind, width).then((u) => { if (live) setUrl(u) }, () => {})
    return () => { live = false }
  }, [item, kind, width])
  return url
}

/** A picture of one of the module's routes for an `<img src>`: '' until it has come. `version` asks again for a changed one. */
export function useBinaryUrl(path: string | null | undefined, version?: string | number): string {
  const [url, setUrl] = useState('')
  useEffect(() => {
    let live = true
    setUrl('')
    if (!path) return
    binaryUrl(path, version).then((u) => { if (live) setUrl(u) }, () => {})
    return () => { live = false }
  }, [path, version])
  return url
}
