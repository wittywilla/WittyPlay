// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The connection of a controller only (hello `watch: false`): presses go out and the server's messages come back,
// with no picture or sound to decode. WebRTC's data channels first, the WebSocket where that can't get through.
import type { Hello, PlayEvent, Signal } from './transport'

export type PadLink = { send(msg: Uint8Array): void; control(msg: object): void; close(): void }
type Heard = (e: PlayEvent & { seats?: { port: number; you?: boolean }[]; ports?: number }) => void

const OPEN_MS = 6000

const parsed = (data: unknown, heard: Heard) => { if (typeof data === 'string') { try { heard(JSON.parse(data)) } catch { /* not ours */ } } }

async function overRtc(signal: Signal, hello: Hello, heard: Heard, lost: () => void): Promise<PadLink> {
  const pc = new RTCPeerConnection()
  let closed = false
  try {
    const input = pc.createDataChannel('input', { ordered: false, maxRetransmits: 0 })
    const events = pc.createDataChannel('events')
    events.onmessage = (m) => parsed(m.data, heard)
    const open = (c: RTCDataChannel) => new Promise<void>((resolve) => { c.onopen = () => resolve() })
    const ready = Promise.all([open(input), open(events)])
    await pc.setLocalDescription(await pc.createOffer())
    await new Promise<void>((resolve) => {
      if (pc.iceGatheringState === 'complete') return resolve()
      pc.onicegatheringstatechange = () => { if (pc.iceGatheringState === 'complete') resolve() }
      setTimeout(resolve, 1500)
    })
    const got = await signal.stream(hello, pc.localDescription!.sdp) // its stream info comes again as the first event
    await pc.setRemoteDescription({ type: 'answer', sdp: got.sdp })
    await Promise.race([ready, new Promise((_, no) => setTimeout(() => no(new Error('the connection couldn’t get through')), OPEN_MS))])
    const gone = () => { if (!closed) { closed = true; pc.close(); lost() } }
    events.onclose = gone
    pc.onconnectionstatechange = () => { if (pc.connectionState === 'failed' || pc.connectionState === 'disconnected') gone() }
    return {
      send: (msg) => { if (input.readyState === 'open') { try { input.send(msg as Uint8Array<ArrayBuffer>) } catch { /* the next state corrects it */ } } },
      control: (msg) => { if (events.readyState === 'open') events.send(JSON.stringify(msg)) },
      close: () => { closed = true; pc.close() },
    }
  } catch (e) {
    pc.close()
    throw e
  }
}

async function overSocket(signal: Signal, hello: Hello, heard: Heard, lost: () => void): Promise<PadLink> {
  if (!signal.openSocket) throw new Error('this game has no WebSocket to connect to')
  const ws = await signal.openSocket()
  ws.binaryType = 'arraybuffer'
  let closed = false
  await new Promise<void>((resolve, reject) => {
    const t = setTimeout(() => { closed = true; ws.close(); reject(new Error('the connection failed')) }, OPEN_MS)
    const opened = () => ws.send(JSON.stringify({ ...hello, type: 'hello' }))
    ws.onopen = opened
    if (ws.readyState === WebSocket.OPEN) opened()
    // The server's first words say the hello was taken.
    ws.onmessage = (m) => { clearTimeout(t); resolve(); parsed(m.data, heard) }
    ws.onclose = () => { clearTimeout(t); reject(new Error('the connection failed')); if (!closed) { closed = true; lost() } }
  })
  return {
    send: (msg) => { if (ws.readyState === WebSocket.OPEN) ws.send(msg as Uint8Array<ArrayBuffer>) },
    control: (msg) => { if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(msg)) },
    close: () => { closed = true; ws.close() },
  }
}

export async function padLink(signal: Signal, heard: Heard, lost: () => void): Promise<PadLink> {
  const hello: Hello = { ...signal.hello(), watch: false }
  if (typeof RTCPeerConnection !== 'undefined') {
    try { return await overRtc(signal, hello, heard, lost) } catch (e: any) {
      if (e?.status === 404) throw e
    }
  }
  return overSocket(signal, hello, heard, lost)
}
