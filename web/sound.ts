// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Sound that arrives over a WebSocket, as Opus packets or plain samples: decoded, and played a little after it comes.
// A core's game has it beside its picture (transport.ts), and an emulator shown through its own desktop has it alone
// (desktopSound.ts).

/** The first byte of a message of sound: samples (a u32 rate, then 16 bits, stereo), or Opus (a u32 timestamp, then a packet). */
export const MSG_PCM = 3, MSG_OPUS = 0x12

const OPUS = { codec: 'opus', sampleRate: 48000, numberOfChannels: 2 }

/** Whether this browser can decode Opus by itself. One that reached the server without HTTPS can't. */
export async function canOpus(): Promise<boolean> {
  const AD = (window as any).AudioDecoder
  if (!AD) return false
  const r = await AD.isConfigSupported(OPUS).catch(() => null)
  return !!r?.supported
}

export class Sound {
  /** The browser let the sound start, or stopped it. */
  onChange?: () => void
  private audio: AudioContext | null = null
  private at = 0
  private gain: GainNode | null = null
  private volume = 1
  private muted = false
  private hold = 0
  private opus: any = null

  /** Says whether Opus can be taken, and makes ready for it. */
  async ready(): Promise<boolean> {
    if (this.opus?.state === 'configured') return true
    if (!await canOpus()) return false
    const AD = (window as any).AudioDecoder
    this.opus = new AD({
      output: (a: any) => {
        const n = a.numberOfFrames
        const l = new Float32Array(n), r = new Float32Array(n)
        a.copyTo(l, { planeIndex: 0, format: 'f32-planar' })
        a.copyTo(r, { planeIndex: a.numberOfChannels > 1 ? 1 : 0, format: 'f32-planar' })
        const rate = a.sampleRate
        a.close()
        this.play(l, r, rate)
      },
      error: () => { this.opus = null; void this.ready() },
    })
    this.opus.configure(OPUS)
    return true
  }

  /** Plays one message. */
  take(data: ArrayBuffer) {
    if (data.byteLength < 6) return
    const kind = new Uint8Array(data, 0, 1)[0]
    if (kind === MSG_OPUS) this.packet(data)
    else if (kind === MSG_PCM) this.samples(data)
  }

  private packet(data: ArrayBuffer) {
    if (this.opus?.state !== 'configured') return
    const ts = new DataView(data).getUint32(1, true)
    const Chunk = (window as any).EncodedAudioChunk
    this.opus.decode(new Chunk({ type: 'key', timestamp: Math.round(ts * 1e6 / 48000), data: new Uint8Array(data, 5) }))
  }

  private samples(data: ArrayBuffer) {
    const rate = new DataView(data).getUint32(1, true)
    const n = Math.floor((data.byteLength - 5) / 4)
    const l = new Float32Array(n), r = new Float32Array(n)
    const v = new DataView(data, 5)
    for (let i = 0; i < n; i++) {
      l[i] = v.getInt16(i * 4, true) / 32768
      r[i] = v.getInt16(i * 4 + 2, true) / 32768
    }
    this.play(l, r, rate)
  }

  // Sound is scheduled in small pieces. Falling too far behind means skipping
  // ahead instead of letting delay grow.
  private play(l: Float32Array, r: Float32Array, rate: number) {
    const n = l.length
    if (n === 0 || rate < 3000 || rate > 384000) return
    const audio = this.context()
    if (!audio || audio.state !== 'running') return // waiting for a tap
    const buf = audio.createBuffer(2, n, rate)
    buf.copyToChannel(l as Float32Array<ArrayBuffer>, 0)
    buf.copyToChannel(r as Float32Array<ArrayBuffer>, 1)
    const now = audio.currentTime
    const lead = 0.03 + this.hold
    if (this.at < now) this.at = now + lead
    if (this.at > now + 0.25 + this.hold) this.at = now + lead
    if (!this.gain) {
      this.gain = audio.createGain()
      this.gain.connect(audio.destination)
      this.applyVolume()
    }
    const src = audio.createBufferSource()
    src.buffer = buf
    src.connect(this.gain)
    src.start(this.at)
    this.at += n / rate
  }

  private context(): AudioContext | null {
    if (!this.audio) {
      try { this.audio = new AudioContext({ latencyHint: 'interactive' }) } catch { return null }
      this.audio.onstatechange = () => this.onChange?.()
    }
    return this.audio
  }

  /** Whether sound that arrives now would be played. */
  get running() { return this.audio?.state === 'running' }
  needsUnmute() { return !this.muted && !this.running }
  /** Starts the sound, or asks the browser to: it may wait for a press on the page. */
  unmute() { void this.context()?.resume().catch(() => {}) }
  /** Leaves the browser nothing to do until `unmute`. */
  rest() { if (this.running) void this.audio!.suspend().catch(() => {}) }

  setVolume(volume: number, muted: boolean) {
    this.volume = Math.max(0, Math.min(1, volume))
    this.muted = muted
    this.applyVolume()
  }
  private applyVolume() { if (this.gain) this.gain.gain.value = this.muted ? 0 : this.volume }
  /** How many seconds of sound to hold back, against crackling on a poor connection. */
  setHold(seconds: number) { this.hold = seconds }

  close() {
    this.onChange = undefined
    try { this.opus?.close() } catch { /* already closed */ }
    this.opus = null
    void this.audio?.close().catch(() => {})
    this.audio = null
    this.gain = null
  }
}
