// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What stands behind everything: the theme's own drawn background, still or slowly moving, or the colours of the game in
// hand. Soft shapes are gradients, never a live blur, and they only move by transform, so a small computer keeps up.
import { useEffect, useRef, useState } from 'react'
import { itemImage } from '../pictures'
import { hue } from './art'
import type { Look } from './look'

/** A picture's colours: the picture drawn into a few squares, which the browser smooths as it stretches them. */
function Colours({ item }: { item: number }) {
  const at = useRef<HTMLCanvasElement>(null)
  const [on, setOn] = useState(false)
  useEffect(() => {
    let live = true
    const wait = window.setTimeout(() => {
      itemImage(item, 'poster', 480).then((url) => {
        const i = new Image()
        i.onload = () => {
          const c = at.current?.getContext('2d')
          if (!live || !c) return
          c.imageSmoothingQuality = 'high'
          c.drawImage(i, 0, i.height * 0.1, i.width, i.height * 0.6, 0, 0, 10, 6)
          setOn(true)
        }
        i.src = url
      }).catch(() => {})
    }, 160) // a finger or a stick running along a row doesn't ask for each
    return () => { live = false; window.clearTimeout(wait) }
  }, [item])
  return <canvas ref={at} width={10} height={6} className={on ? 'on' : ''} />
}

export function Scene({ look, item, console: c }: { look: Look; item: number | null; console?: string }) {
  const own = look.background === 'game'
  return (
    <div className={`w-scene${look.background === 'moving' ? ' moves' : ''}`} aria-hidden="true">
      <span className="w-orb a" style={own && c ? { ['--glow-1' as string]: hue(c) } : undefined} /><span className="w-orb b" /><span className="w-orb c" /><span className="w-orb d" /><span className="w-pattern" />
      {own && item !== null && <div className="w-colours"><Colours key={item} item={item} /></div>}
      <span className="w-shade" />
    </div>
  )
}
