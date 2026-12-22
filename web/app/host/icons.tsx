// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Some icon shapes follow Google's Material Icons (Apache-2.0); see THIRD_PARTY_LICENSES.md.
// Inline SVG icons (no icon-font dependency).
type P = { size?: number; className?: string }
const S = ({ d, size = 20, fill = 'currentColor', className }: { d: string; size?: number; fill?: string; className?: string }) => (
  <svg viewBox="0 0 24 24" width={size} height={size} fill={fill} className={className} aria-hidden="true"><path d={d} /></svg>
)
export const IconFilm = (p: P) => <S {...p} d="M4 4h16v16H4zM6 6v2h2V6zm0 4v2h2v-2zm0 4v2h2v-2zm10-8v2h2V6zm0 4v2h2v-2zm0 4v2h2v-2zM10 6v12h4V6z" />
export const IconPlay = (p: P) => <S {...p} d="M8 5v14l11-7z" />
export const IconClose = (p: P) => <S {...p} d="M19 6.4L17.6 5 12 10.6 6.4 5 5 6.4l5.6 5.6L5 17.6 6.4 19l5.6-5.6 5.6 5.6 1.4-1.4-5.6-5.6z" />
export const IconUp = (p: P) => <S {...p} d="M7.4 15.4L12 10.8l4.6 4.6L18 14l-6-6-6 6z" />
export const IconDown = (p: P) => <S {...p} d="M7.4 8.6L12 13.2l4.6-4.6L18 10l-6 6-6-6z" />
export const IconLeft = (p: P) => <S {...p} d="M15.4 7.4L10.8 12l4.6 4.6L14 18l-6-6 6-6z" />
export const IconRight = (p: P) => <S {...p} d="M8.6 7.4L13.2 12l-4.6 4.6L10 18l6-6-6-6z" />
export const IconRefresh = (p: P) => <S {...p} d="M17.6 6.4A8 8 0 004.3 10h2.1a6 6 0 019.8-2.2L13 11h7V4zm-11.2 11.2A8 8 0 0019.7 14h-2.1a6 6 0 01-9.8 2.2L11 13H4v7z" />
export const IconCheck = (p: P) => <S {...p} d="M9 16.2l-3.5-3.5L4 14.2 9 19.2 20 8.2l-1.4-1.4z" />
export const IconInfo = (p: P) => <S {...p} d="M11 7h2v2h-2zm0 4h2v6h-2zm1-9a10 10 0 100 20 10 10 0 000-20z" />
// The icon for a kind of library.
export const IconGamepad = (p: P) => <S {...p} d="M7 7h10a5 5 0 015 5v3.5a3.5 3.5 0 01-6.4 2L14 16h-4l-1.6 1.5A3.5 3.5 0 012 15.5V12a5 5 0 015-5zm0 2.5V11H5.5v1.5H7V14h1.5v-1.5H10V11H8.5V9.5zM16 10a1 1 0 100 2 1 1 0 000-2zm2.5 2.5a1 1 0 100 2 1 1 0 000-2z" />
