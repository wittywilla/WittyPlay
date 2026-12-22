// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Which server platforms a core runs on, and how it draws there: the server's coreSupport, in
// words. Every device plays every game, since the server runs it and streams it, so what
// matters is the server's platform. See docs/GAMING-API.md, "Which platforms a core runs on".

export type Draws = 'gpu' | 'cpu' | 'cpu-fallback' | 'none'
export type PlatformSupport = { os: string; arch?: string; build: boolean; draws: Draws; api?: 'opengl' | 'vulkan' | 'metal'; note?: string }
export type CoreSupport = { here: PlatformSupport; platforms: PlatformSupport[] }

const osNames: Record<string, string> = { windows: 'Windows', linux: 'Linux', macos: 'macOS', freebsd: 'FreeBSD' }
const archNames: Record<string, Record<string, string>> = {
  linux: { arm64: 'ARM64', arm32: '32-bit ARM' },
  macos: { x64: 'Intel', arm64: 'Apple silicon' },
}

export const platformName = (p: { os: string; arch?: string }) => {
  const os = osNames[p.os] || p.os
  const arch = p.arch ? archNames[p.os]?.[p.arch] : undefined
  return arch ? `${os} (${arch})` : os
}

export const drawsWords: Record<Draws, string> = {
  gpu: 'on a graphics card',
  cpu: 'by the processor',
  'cpu-fallback': 'by the processor, slower',
  none: 'can’t play',
}
