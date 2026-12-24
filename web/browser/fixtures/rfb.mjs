// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A stand-in for an emulator's own desktop: the server's side of RFB 3.8 as KasmVNC speaks it, which draws one plain
// picture and keeps every key and pointer message it is sent. Beside it, the sound: a tone made for these tests.
import { readFileSync } from 'node:fs'
import { CONTROLS } from './player.mjs'
import { GAMES } from './common.mjs'
import { everyView } from './views.mjs'

const TONE = JSON.parse(readFileSync(new URL('tone.json', import.meta.url), 'utf8'))
/** How many times a second the tone swings. */
export const HZ = TONE.hz
const opus = TONE.packets.map((p, n) => {
  const b = Buffer.concat([Buffer.from([0x12, 0, 0, 0, 0]), Buffer.from(p, 'base64')])
  b.writeUInt32LE(n * 480, 1)
  return b
})
const samples = opus.map((_, n) => {
  const b = Buffer.alloc(5 + 480 * 4)
  b[0] = 3
  b.writeUInt32LE(48000, 1)
  for (let i = 0; i < 480; i++) for (const c of [0, 2]) b.writeInt16LE(Math.round(2000 * Math.sin((2 * Math.PI * HZ * (n * 480 + i)) / 48000)), 5 + i * 4 + c)
  return b
})

export const WIDTH = 320, HEIGHT = 200
export const COLOUR = [30, 160, 90]

const u16 = (n) => [n >> 8, n & 255]
const u32 = (n) => [...u16(n >>> 16), ...u16(n & 0xffff)]
const named = (s) => [...u32(s.length), ...Buffer.from(s)]

// The length of each message a page may send, once its first bytes are here. A pointer message is KasmVNC's.
const LENGTHS = { 0: () => 20, 2: (b) => (b.length < 4 ? 4 : 4 + 4 * b.readUInt16BE(2)), 3: () => 10, 4: () => 8, 5: () => 11, 255: () => 12 }

export class StandIn {
  constructor() {
    this.keys = []
    this.pointers = []
    this.wrong = []
    this.connections = []
    this.sounds = []
  }

  /** The answer to `kasmSocket`. */
  socket = (socket, { path }) => {
    this.connections.push({ socket, path })
    let have = Buffer.alloc(0), step = 0, drawn = false
    const steps = [
      [12, () => socket.send(Buffer.from([1, 1]))],
      [1, () => socket.send(Buffer.from(u32(0)))],
      [1, () => socket.send(Buffer.from([...u16(WIDTH), ...u16(HEIGHT), 32, 24, 0, 1, ...u16(255), ...u16(255), ...u16(255), 16, 8, 0, 0, 0, 0, ...named('desktop')]))],
    ]
    socket.on('message', (m) => {
      if (typeof m === 'string') { this.wrong.push(m); return }
      have = Buffer.concat([have, m])
      for (;;) {
        if (step < steps.length) {
          const [n, then] = steps[step]
          if (have.length < n) return
          have = have.subarray(n)
          step++
          then()
          continue
        }
        if (!have.length) return
        const length = LENGTHS[have[0]]
        if (!length) { this.wrong.push(`message ${have[0]}`); have = Buffer.alloc(0); return }
        const n = length(have)
        if (have.length < n) return
        const one = have.subarray(0, n)
        have = have.subarray(n)
        if (one[0] === 4) this.keys.push({ down: one[1] === 1, key: one.readUInt32BE(4) })
        if (one[0] === 255) this.keys.push({ down: one.readUInt16BE(2) === 1, key: one.readUInt32BE(4) })
        if (one[0] === 5) this.pointers.push({ buttons: one.readUInt16BE(1), x: one.readUInt16BE(3), y: one.readUInt16BE(5) })
        if (one[0] === 3 && !drawn) { drawn = true; this.draw(socket) }
      }
    })
    socket.send(Buffer.from('RFB 003.008\n'))
  }

  /** The answer to `desktopSoundSocket`: the tone, for as long as it is open. */
  sound = (socket, { path, query }) => {
    const one = { socket, path, query, open: true }
    this.sounds.push(one)
    const packets = query.as === 'pcm' ? samples : opus
    let n = 0
    const every = setInterval(() => socket.send(packets[n++ % packets.length]), 10)
    socket.on('close', () => { clearInterval(every); one.open = false })
  }

  draw(socket) {
    // What KasmVNC says of its own accord: someone joined, a clipboard of two kinds, and two questions. One of them
    // comes in two pieces.
    const own = Buffer.from([253, ...named('someone'), 180, 2, 10, ...Buffer.from('text/plain'), ...named('hello'), 9, ...Buffer.from('image/png'), ...named('123'), 179, 187])
    socket.send(own.subarray(0, 20))
    socket.send(own.subarray(20))
    const pixels = Buffer.alloc(WIDTH * HEIGHT * 4)
    for (let i = 0; i < pixels.length; i += 4) pixels.set([...COLOUR, 255], i)
    socket.send(Buffer.concat([Buffer.from([0, 0, ...u16(1), ...u16(0), ...u16(0), ...u16(WIDTH), ...u16(HEIGHT), ...u32(0)]), pixels]))
  }

  get last() { return this.connections.at(-1).socket }
}

export const TICKET = 'ab'.repeat(32)
const AT = '/api/v2/modules/wittyplay/docker/sessions/d1'
export const DESKTOP = { id: 'd1', emulator: 'testemu', name: 'Test emulator', backend: 'docker+kasmvnc', desktop: TICKET, stop: AT, pause: `${AT}/pause`, resume: `${AT}/resume`, width: 1280, height: 720, fps: 60, players: 1, notices: [] }

/** A game played through its emulator's own desktop, which is `standIn`. */
export const onDesktop = (standIn, { routes = {}, sockets = {}, ...more } = {}) => ({
  view: 'player',
  params: { item: '301', emulator: 'testemu' },
  sockets: { kasmSocket: standIn.socket, desktopSoundSocket: standIn.sound, ...sockets },
  routes: { ...everyView('player').routes, getGame: GAMES[0], getConsoleControls: CONTROLS, playGameEmulator: DESKTOP, stopDockerSession: {}, pauseDockerSession: {}, resumeDockerSession: {}, ...routes },
  ...more,
})
