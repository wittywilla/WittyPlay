// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A made-up game being played: what the player asks for, and a stream that sends it one picture over
// the socket, the way the module streams to a browser that has no other way (JPEG over WebSocket).
import { reply } from '../host.mjs'
import { png } from '../png.mjs'
import { CONSOLES, GAMES } from './common.mjs'
import { everyView } from './views.mjs'

export const SESSION = { id: 's1', itemId: 301, title: 'Test game 1', console: 'nes', core: 'Test core', width: 256, height: 224, aspect: 4 / 3, fps: 60, sampleRate: 48000, resumed: false, modes: [{ id: 'ws-jpeg', video: ['jpeg'], audio: 'pcm', input: 'socket' }], maxSpeed: 4 }

const DEFAULTS = {
  'states.confirm': true, 'states.quickSlot': 1, 'emulation.pauseHidden': true,
  'hotkeys.key.screenshot': 'F8', 'hotkeys.pad.screenshot': 'r3', 'hotkeys.padModifier': 'select', 'hotkeys.padCombos': true,
  'osd.on': false, 'osd.corner': 'tl', 'osd.size': 'normal',
}

export const settings = (values) => ({ resolved: { values: { ...DEFAULTS, ...values }, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 })

const base = everyView('player').routes.getConsoleControls
// The console's controls, with a controller's buttons 8 and 11 as the pad's Select (2) and R3 (15).
export const CONTROLS = { ...base, defaults: { ...base.defaults, gamepad: { 2: { b: 8 }, 15: { b: 11 } }, options: { deadzone: 0.15, threshold: 0.5, stickDpad: false, turboHz: 12 } } }

export const STATS = { gameFps: 60, sentFps: 60, skipped: 0, encodedFps: 60, encodeMs: 4.2, kbps: 2500, droppedFrames: 3, width: 256, height: 224, core: 'Test core', encoder: 'test-encoder', speed: 1 }

const saved = (slot, more) => ({ slot, updatedAt: 1_790_000_000, size: 1000, hasThumb: false, ...more })
export const SAVES = [saved(1, { name: 'Before the boss' }), saved(2)]

const picture = png(256, 224)
// Byte 2 says a picture follows.
const jpeg = Buffer.concat([Buffer.from([2]), picture])
const nanos = () => BigInt(Date.now()) * 1_000_000n

// The stream's timing messages (web/latency.ts): a ping is answered, and each frame's record goes before its picture.
function pong(ping) {
  const b = Buffer.alloc(17)
  b[0] = 0xf2
  ping.copy(b, 1, 1, 9)
  b.writeBigInt64LE(nanos(), 9)
  return b
}
function record(seq) {
  const b = Buffer.alloc(82)
  b[0] = 0xf4
  b.writeUInt32LE(seq, 2)
  b.writeUInt32LE(seq, 10)
  const t = nanos()
  for (let i = 0; i < 8; i++) b.writeBigInt64LE(t + BigInt(i - 8) * 1_000_000n, 18 + i * 8)
  return b
}

const stream = (socket) => {
  let seq = 0
  socket.on('message', (m) => {
    if (typeof m !== 'string') {
      if (m[0] !== 0xf1) return
      socket.send(pong(m))
      socket.send(record(++seq))
      socket.send(jpeg)
      return
    }
    if (JSON.parse(m).type !== 'hello') return
    socket.send(JSON.stringify({ type: 'stream', v: 2, conn: 'c1', transport: 'ws', video: 'jpeg', audio: 'pcm', width: 256, height: 224, aspect: 4 / 3, fps: 60, rate: 48000, turns: 0, ports: 2, motion: false, pace: 1, seats: [], kbps: 2500, away: false }))
    socket.send(jpeg)
  })
}

// A stream that goes on sending pictures, as a game being played does: a recording needs them.
const moving = (socket) => {
  stream(socket)
  const t = setInterval(() => socket.send(jpeg), 50)
  socket.on('close', () => clearInterval(t))
}

/** The player with a game open. `values` are the person's settings, `routes` more or other answers. */
export const playing = ({ values = {}, routes = {}, params = { item: '301' }, live = false, ...more } = {}) => ({
  view: 'player',
  params,
  sockets: { openPlayStreamSocket: live ? moving : stream },
  routes: {
    ...everyView('player').routes,
    getGame: GAMES[0],
    getConsoleControls: CONTROLS,
    listGameConsoles: CONSOLES,
    getGameSettings: settings(values),
    putGameSettings: settings(values),
    playGame: SESSION,
    getPlay: SESSION,
    actPlay: { ok: true },
    stopPlay: {},
    listGameSaves: SAVES,
    getPlayStats: STATS,
    keepPlayScreenshot: reply(201, { name: '1790000000000000000.png', itemId: 301, url: '/modules/wittyplay/games/301/shots/1790000000000000000.png' }),
    ...routes,
  },
  ...more,
})

/** A controller the page can see; the test presses its buttons with `press`. Buttons follow the standard layout. */
export const GAMEPAD = `
  window.__buttons = new Set()
  const pad = () => ({ id: 'Test controller (STANDARD GAMEPAD)', index: 0, connected: true, mapping: 'standard', timestamp: performance.now(), axes: [0, 0, 0, 0],
    buttons: Array.from({ length: 17 }, (_, i) => ({ pressed: window.__buttons.has(i), touched: window.__buttons.has(i), value: window.__buttons.has(i) ? 1 : 0 })) })
  navigator.getGamepads = () => [pad()]
`
