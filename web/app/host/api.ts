// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the old pages took from the server's api.ts: the route calls (../api, over the view bridge), the shapes of what the
// routes answer, and a few formatters. The helpers that built synchronous server addresses (posterUrl, mediaUrl, ...) are gone:
// a view has no address to a server, so a picture comes from useItemImage / useBinaryUrl (../pictures) and a file goes up with
// upload (../api). docs/port/web-kit.md lists what replaces each.
import { api, ApiError, upload } from '../api'
import { saveText } from './download'

export { api, ApiError, upload }

export type User = { id: number; name: string; displayName?: string; showUsername?: boolean; isAdmin: boolean; createdAt?: number; kind?: 'adult' | 'kids' | 'guest'; hasPassword?: boolean; twoFactor?: boolean; avatar?: string }
// `name` is the username; a profile name is what people are called around the app.
export const profileName = (u: Pick<User, 'name' | 'displayName'>) => u.displayName || u.name
// What the corner of the screen says, which is each person's choice.
export const cornerName = (u: Pick<User, 'name' | 'displayName' | 'showUsername'>) => (u.showUsername ? u.name : profileName(u))

export type KindLimit = { maxAge: number; allowUnrated: boolean }
export type Access = {
  maxAge: number; allowUnrated: boolean; libraries: number[]; blockGenres: string[]
  allowItems: number[]; blockItems: number[]; allowShows: number[]; blockShows: number[]
  liveTv: boolean; libraryChannels: boolean; tunerChannels: boolean
  kinds?: Record<string, KindLimit>
  onlyGenres?: string[]; blockTags?: string[]
  allowCollections?: number[]; blockCollections?: number[]
  off?: string[]
  pinToLeave?: boolean
}
export type UserView = User & { access: Access | null }

export type Library = {
  id: number; name: string; type: string; console?: string; paths: string[]; createdAt: number
  lastScanAt: number | null; scanning: boolean; scanMode?: 'changes' | 'full'
  itemCount: number; showMain?: boolean; readOnly?: boolean
  foreignNfo?: boolean
}

export type Progress = { positionSec: number; durationSec: number; watched: boolean; discTitle?: number; updatedAt: number; resumeSec?: number }

/** A game item, as the games routes answer it. */
export type Item = {
  id: number; libraryId: number; kind: string; path: string
  title: string; sortTitle: string; year: number | null; overview: string; tagline: string; genres: string[]
  rating: number | null; contentRating: string; studio: string; runtimeSec: number
  poster: string; backdrop: string; container: string; videoCodec: string; audioDirect?: boolean; reader?: 'epub' | 'cbz' | 'pdf'; width: number; height: number
  discSource?: 'dvd' | 'bluray'
  audioLangs: string[]; subLangs: string[]; provider: string; providerId: string
  sizeBytes: number; addedAt: number; updatedAt: number; progress?: Progress
  showId?: number; showTitle?: string; season?: number; episode?: number; episodeEnd?: number; aired?: string; nextId?: number
  playMode: '' | 'menu' | 'title'; insertFx: '' | 'on' | 'off'
  startMode?: 'menu' | 'title'; insertEffect?: boolean
  introStart?: number; introEnd?: number
  artist?: string; album?: string; albumArtist?: string; track?: number; discNo?: number
  reading?: '' | 'ltr' | 'rtl' | 'webtoon'
  /** Games: the console it runs on. */
  console?: string
  /** Games: its other names, each only when known. */
  titles?: { native?: string; english?: string; romanized?: string }
  cdDisc?: number
}

export type ArtCandidate = { url: string; source: 'local' | 'tmdb' | 'tvdb' | 'tvmaze' | 'anilist' | 'current' | string }

/** A date and time for people. */
export const fmtDateTime = (when: number | string | Date) => new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' }).format(typeof when === 'number' && when < 1e11 ? when * 1000 : new Date(when))

/**
 * Saves a text a route answered as a file of the person's (the host asks where). For a route that answers text; bytes go through
 * binaryUrl (../api). `path` is an old route path, `name` the file's name.
 */
export async function download(path: string, name: string, type = 'application/json'): Promise<boolean> {
  const r = await api.get<unknown>(path)
  return saveText(name, type, typeof r === 'string' ? r : JSON.stringify(r, null, 2))
}

// Kept so a page can tell a failure from the host's: the bridge's own errors have a message and nothing more.
export const isHostError = (e: unknown) => !(e instanceof ApiError) && e instanceof Error
