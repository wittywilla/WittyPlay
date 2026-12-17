// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game's picture, and the module's own pictures (a save's thumbnail, a console photo, a brand logo), in a view. A view has
// no address of the server to build into a src: the host answers one (witty.image for an item, the module's route for the
// rest), so each picture is asked for and drawn once it has come (pictures.ts).
import { useEffect, useState, type ImgHTMLAttributes } from 'react'
import { binaryUrl } from '../api'
import { useBinaryUrl, useItemImage, type PictureKind } from '../pictures'

type Img = Omit<ImgHTMLAttributes<HTMLImageElement>, 'src' | 'alt'> & { alt?: string }

/** How wide covers are asked for: as big as they'll be seen on this screen (a dense screen takes the bigger copy). */
const dense = () => (window.devicePixelRatio || 1) * window.innerWidth > 2000
export const COVER_WIDTH = { card: () => (dense() ? 480 : 320), hero: () => (dense() ? 800 : 480), tiny: () => 48, dock: () => 96 }
export type CoverSize = keyof typeof COVER_WIDTH

/** The address of a game's cover at a size, '' until it has come or when the game has no picture. */
export function useCover(item: { id: number | string; poster?: unknown } | null | undefined, size: CoverSize = 'card', kind: PictureKind = 'primary'): string {
  return useItemImage(item && item.poster ? item.id : null, kind, COVER_WIDTH[size]())
}

/** An item's picture as an `<img>`; nothing is drawn until the address has come. */
export function ItemPicture({ item, kind = 'primary', width, alt = '', ...img }: { item: number | string | null | undefined; kind?: PictureKind; width?: number } & Img) {
  const url = useItemImage(item, kind, width)
  return url ? <img src={url} alt={alt} {...img} /> : null
}

/** A game's cover (its poster) at a size, drawn only when the game has one. */
export function Cover({ item, size = 'card', alt = '', ...img }: { item: { id: number | string; poster?: unknown }; size?: CoverSize } & Img) {
  const url = useCover(item, size)
  return url ? <img src={url} alt={alt} {...img} /> : null
}

/** A picture of one of the module's routes as an `<img>`; `version` asks again for a changed one. */
export function BinaryPicture({ path, version, alt = '', ...img }: { path: string | null | undefined; version?: string | number } & Img) {
  const url = useBinaryUrl(path, version)
  return url ? <img src={url} alt={alt} {...img} /> : null
}

/** A save's thumbnail (slot 0 is the automatic save). */
export function SaveThumb({ game, save, version, ...img }: { game: number; save: number; version: number } & Img) {
  return <BinaryPicture path={`/modules/wittyplay/games/${game}/saves/${save}/thumb`} version={version} {...img} />
}

/** The route of a brand logo's picture (api.json getBrandLogoImage); `version` is the logo's, so a changed one is asked for again. */
export const brandLogoPath = (l: { id: number | string; version?: number }, variant: 'white' | 'dark' | 'original') => `/game-logos/${l.id}/image?variant=${variant}${l.version !== undefined ? `&v=${l.version}` : ''}`

/** A brand logo's address, '' until it has come. */
export function useBrandLogoUrl(l: { id: number | string; version?: number } | null | undefined, variant: 'white' | 'dark' | 'original'): string {
  return useBinaryUrl(l ? brandLogoPath(l, variant) : null, l?.version)
}

/** A picture whose address the module's own metadata names: a route of the module (`/api/...`) is asked for through the bridge, a full address or a data address is used as it is. */
export const displayUrl = (url: string): Promise<string> => (url.startsWith('/') ? binaryUrl(url) : Promise.resolve(url))

export function useModulePicture(url: string | null | undefined): string {
  const [src, setSrc] = useState('')
  useEffect(() => {
    let live = true
    setSrc('')
    if (url) displayUrl(url).then((u) => { if (live) setSrc(u) }, () => {})
    return () => { live = false }
  }, [url])
  return src
}

/** The same as an `<img>`. */
export function ModulePicture({ url, alt = '', ...img }: { url: string | null | undefined } & Img) {
  const src = useModulePicture(url)
  return src ? <img src={src} alt={alt} {...img} /> : null
}

/** A downloaded console logo: white (or its original, when opaque) unless a variant is asked for. */
export type BrandRef = { id: number | string; version?: number; opaque?: boolean }
export const brandVariant = (b: BrandRef, variant: 'white' | 'dark' | 'original' = 'white') => (b.opaque ? 'original' : variant)

/** A brand logo as an `<img>`. */
export function BrandLogoPicture({ logo, variant = 'white', alt = '', ...img }: { logo: BrandRef | null | undefined; variant?: 'white' | 'dark' | 'original' } & Img) {
  const url = useBrandLogoUrl(logo, logo ? brandVariant(logo, variant) : 'white')
  return url ? <img src={url} alt={alt} {...img} /> : null
}
