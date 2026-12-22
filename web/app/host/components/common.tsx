// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import type { CSSProperties } from 'react'
import { avatarColor } from '../ui/avatarColor'
import { useApp } from '../state'
import { ScanControl, type ScanMode, type ScanProgress } from './ScanControl'

// The shared parts, under the names pages import them by.
export { CardRow, EmptyState, LoadError, PageSkeleton, SkeletonGrid, Spinner } from '../ui/Surface'

// A colour of its own for something without a real poster: worked out from its title, so it never changes.
export const artHue = (title: string) => {
  let h = 0
  for (const c of title) h = (h * 31 + c.charCodeAt(0)) % 360
  return h
}

// Artwork for something without a picture: a colour of its own, with the title on it (or label, a short word for the art
// alone, such as a console's name), so a cover without a picture still says what it is.
export function Placeholder({ title, label }: { title: string; label?: string }) {
  const h = artHue(title)
  return (
    <div className={'ph art-ph' + (label ? ' labelled' : '')} style={{ '--ph-art': `linear-gradient(155deg, hsl(${h} 32% 28%), hsl(${(h + 40) % 360} 38% 15%))`, '--ph': avatarColor(title) } as CSSProperties} aria-hidden="true">
      <b>{label || title}</b>
    </div>
  )
}

// ScanButton: Scan for changes and Full rescan (ScanControl), for administrators.
export function ScanButton({ lib, progress, onStarted }: { lib: { id: number; name: string }; progress?: ScanProgress | null; onStarted?: (mode: ScanMode) => void }) {
  const { user } = useApp()
  if (!user?.isAdmin) return null
  return <ScanControl lib={lib} progress={progress} onStarted={onStarted} />
}

// Brand is the server's name in the corner. The colouring the server gave it (brandName.ts) is the host's; here it is plain words in
// the accent colour.
export function Brand({ name }: { name: string; colouring?: string; oneLine?: boolean }) {
  return <span className="brand-name" title={name || undefined}>{name || 'WittyPlay'}</span>
}
