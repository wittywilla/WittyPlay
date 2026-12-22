// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
"use strict";
(() => {
  // web/latency.ts
  var TIMING_PING = 241;
  var TIMING_PONG = 242;
  var TIMING_SUBSCRIBE = 243;
  var TIMING_RECORD = 244;
  var TIMING_LATENCY = 245;
  var TIMING_SHIFT = 246;
  var TIMING_KEYFRAME = 247;
  var TIMING_DIRECT = 248;
  var RECORD_SIZE = 1 + 1 + 4 * 4 + 8 * 8;
  function parseRecord(b, toLocal) {
    if (b.byteLength !== RECORD_SIZE) return null;
    const v = new DataView(b);
    if (v.getUint8(0) !== TIMING_RECORD) return null;
    const at = (i) => {
      const n = v.getBigInt64(18 + i * 8, true);
      return n === 0n ? 0 : toLocal(n);
    };
    return {
      key: v.getUint8(1) === 1,
      seq: v.getUint32(2, true),
      inputSeq: v.getUint32(6, true),
      rtp: v.getUint32(10, true),
      size: v.getInt32(14, true),
      inputServer: at(0),
      inputHost: at(1),
      runStart: at(2),
      runEnd: at(3),
      serverIn: at(4),
      encIn: at(5),
      encOut: at(6),
      sent: at(7)
    };
  }
  var ClockSync = class {
    best = Infinity;
    bestAt = 0;
    offset = 0n;
    // server nanos minus (page ms * 1e6)
    ready = false;
    ping() {
      const b = new ArrayBuffer(9);
      const v = new DataView(b);
      v.setUint8(0, TIMING_PING);
      v.setFloat64(1, performance.now(), true);
      return b;
    }
    // Takes a reply. Answers false if it isn't one.
    pong(b) {
      if (b.byteLength !== 17 || new DataView(b).getUint8(0) !== TIMING_PONG) return false;
      const v = new DataView(b);
      const sent = v.getFloat64(1, true);
      const server = v.getBigInt64(9, true);
      const now = performance.now();
      const rtt = now - sent;
      if (rtt <= this.best * 1.2 || now - this.bestAt > 2e4) {
        this.best = Math.min(rtt, this.best * 1.2);
        this.bestAt = now;
        this.offset = server - BigInt(Math.round((sent + now) / 2 * 1e6));
        this.ready = true;
      }
      return true;
    }
    get synced() {
      return this.ready;
    }
    get rttMs() {
      return this.best;
    }
    toLocal = (unixNanos) => Number(unixNanos - this.offset) / 1e6;
  };
  var Series = class {
    constructor(cap = 600) {
      this.cap = cap;
    }
    cap;
    a = [];
    add(v) {
      if (!Number.isFinite(v)) return;
      if (this.a.length >= this.cap) this.a.shift();
      this.a.push(v);
    }
    get count() {
      return this.a.length;
    }
    percentile(p) {
      if (!this.a.length) return NaN;
      const s = [...this.a].sort((x, y) => x - y);
      return s[Math.min(s.length - 1, Math.floor(p * s.length))];
    }
    get median() {
      return this.percentile(0.5);
    }
    get p95() {
      return this.percentile(0.95);
    }
    clear() {
      this.a = [];
    }
  };
  var KEEP = 256;
  var LatencyMeter = class {
    clock = new ClockSync();
    frames = {
      core: new Series(),
      toServer: new Series(),
      queue: new Series(),
      encode: new Series(),
      send: new Series(),
      network: new Series(),
      decode: new Series(),
      display: new Series(),
      total: new Series()
    };
    presses = { uplink: new Series(100), toRunner: new Series(100), waitCore: new Series(100), photon: new Series(100) };
    framesSeen = 0;
    records = /* @__PURE__ */ new Map();
    bySeq = /* @__PURE__ */ new Map();
    waiting = /* @__PURE__ */ new Map();
    pressSeq = 0;
    pressAt = /* @__PURE__ */ new Map();
    lastInput = 0;
    // Every press's whole journey, for the test page. Off in normal use.
    log = null;
    // Takes what the server sends on the timing channel.
    message(b) {
      if (this.clock.pong(b)) return;
      if (!this.clock.synced) return;
      const r = parseRecord(b, this.clock.toLocal);
      if (!r) return;
      const pending = this.waiting.get(r.rtp);
      this.records.set(r.rtp, r);
      this.bySeq.set(r.seq & 65535, r);
      if (pending) {
        this.waiting.delete(r.rtp);
        this.join(r, pending);
      }
      if (this.records.size > KEEP) {
        const first = this.records.keys().next().value;
        this.records.delete(first);
      }
      if (this.bySeq.size > KEEP) {
        const first = this.bySeq.keys().next().value;
        this.bySeq.delete(first);
      }
    }
    // A frame's record by its number, or null if it hasn't arrived.
    bySequence(seq) {
      return this.bySeq.get(seq & 65535) ?? null;
    }
    byRtp(rtp) {
      return this.records.get(rtp) ?? null;
    }
    // Says that a frame has reached the screen.
    shown(p) {
      this.framesSeen++;
      const r = p.seq != null ? this.bySeq.get(p.seq & 65535) : p.rtp != null ? this.records.get(p.rtp) : void 0;
      if (r) {
        this.join(r, p);
        return;
      }
      if (p.rtp != null) {
        this.waiting.set(p.rtp, p);
        if (this.waiting.size > 32) this.waiting.delete(this.waiting.keys().next().value);
      }
    }
    // Numbers a press, and says the number to send with it.
    press(at = performance.now()) {
      this.pressSeq = this.pressSeq + 1 >>> 0;
      if (this.pressSeq === 0) this.pressSeq = 1;
      this.pressAt.set(this.pressSeq, at);
      if (this.pressAt.size > 64) this.pressAt.delete(this.pressAt.keys().next().value);
      return this.pressSeq;
    }
    // What the numbers on screen show: the middle of recent frames and presses.
    summary() {
      const f = this.frames;
      if (f.total.count < 10) return null;
      const value = (s) => s.count ? s.median : void 0;
      return {
        press: this.presses.photon.count >= 3 ? this.presses.photon.median : void 0,
        frames: f.total.count,
        total: f.total.median,
        core: value(f.core),
        encode: value(f.encode),
        toNetwork: (value(f.toServer) ?? 0) + (value(f.queue) ?? 0) + (value(f.send) ?? 0),
        network: value(f.network),
        decode: value(f.decode),
        display: value(f.display),
        worst: f.total.p95
      };
    }
    join(r, p) {
      const f = this.frames;
      const t = {
        core: r.runEnd - r.runStart,
        toServer: r.serverIn - r.runEnd,
        queue: r.encIn - r.serverIn,
        encode: r.encOut - r.encIn,
        send: r.sent - r.encOut,
        network: p.received != null ? p.received - r.sent : NaN,
        decode: p.received != null ? p.presented - p.received : NaN,
        display: p.displayAt - p.presented,
        total: p.displayAt - r.runEnd
      };
      for (const k of Object.keys(t)) f[k].add(t[k]);
      this.finishPresses(r, p, t);
    }
    // The first frame on the screen that saw a press is what that press looked like.
    finishPresses(r, p, t) {
      if (!r.inputSeq || r.inputSeq === this.lastInput) return;
      this.lastInput = r.inputSeq;
      for (const [seq, at] of this.pressAt) {
        if (seq > r.inputSeq) continue;
        this.pressAt.delete(seq);
        if (seq !== r.inputSeq) continue;
        const it = {
          ...t,
          uplink: r.inputServer - at,
          toRunner: r.inputHost - r.inputServer,
          waitCore: r.runStart - r.inputHost,
          photon: p.displayAt - at
        };
        this.presses.uplink.add(it.uplink);
        this.presses.toRunner.add(it.toRunner);
        this.presses.waitCore.add(it.waitCore);
        this.presses.photon.add(it.photon);
        this.log?.push(it);
      }
    }
  };
  var PhaseLock = class {
    constructor(send, margin = 3) {
      this.send = send;
      this.margin = margin;
    }
    send;
    waits = [];
    floor = Infinity;
    lastDecision = 0;
    lastShift = 0;
    settled = false;
    gaveUp = false;
    period = 16.7;
    lastDisplay = 0;
    shifted = 0;
    margin;
    shown(p) {
      const wait = p.displayAt - p.presented;
      if (!Number.isFinite(wait) || wait < 0) return;
      if (this.lastDisplay) {
        const d = p.displayAt - this.lastDisplay;
        if (d > 4 && d < 60) this.period += (d - this.period) * 0.02;
      }
      this.lastDisplay = p.displayAt;
      this.waits.push(wait);
      const now = p.presented;
      if (this.waits.length < 20 || now - this.lastDecision < 500) return;
      const sorted = [...this.waits].sort((a, b) => a - b);
      this.waits = [];
      this.lastDecision = now;
      this.decide(sorted[sorted.length >> 1]);
    }
    decide(wait) {
      const T = this.period;
      if (this.gaveUp) return;
      if (!this.settled && this.shifted > T * 1.2) {
        this.gaveUp = true;
        return;
      }
      if (wait - this.floor > T / 2) {
        const back = T - (wait - this.floor) + this.margin + Math.max(this.lastShift, 0);
        this.move(-Math.min(back, T));
        this.settled = true;
        return;
      }
      if (wait < this.floor) this.floor = wait;
      if (!this.settled) {
        this.move(Math.min(2, T / 8));
        return;
      }
      const over = wait - this.floor - this.margin;
      if (over > 2) this.move(Math.min(over, T / 4));
    }
    move(ms) {
      this.lastShift = ms;
      this.shifted += ms;
      this.send(ms);
    }
  };
  var SteadinessWatch = class {
    constructor(say2) {
      this.say = say2;
    }
    say;
    gaps = new Series(120);
    last = 0;
    uneven = false;
    since = 0;
    shown(p) {
      if (this.last) this.gaps.add(p.presented - this.last);
      this.last = p.presented;
      if (this.gaps.count < 120) return;
      const typical = this.gaps.median;
      const bad = this.gaps.p95 > typical * 2.5 + 8;
      if (bad === this.uneven) {
        this.since = p.presented;
        return;
      }
      if (p.presented - this.since > (bad ? 3e3 : 2e4)) {
        this.uneven = bad;
        this.since = p.presented;
        this.say(bad);
      }
    }
  };
  function watchVideo(v, onFrame) {
    const el = v;
    if (!el.requestVideoFrameCallback) return () => {
    };
    let stop = false;
    let id = 0;
    const step = (_now, meta) => {
      if (stop) return;
      onFrame({ rtp: meta.rtpTimestamp, received: meta.receiveTime, presented: meta.presentationTime, displayAt: meta.expectedDisplayTime }, meta);
      id = el.requestVideoFrameCallback(step);
    };
    id = el.requestVideoFrameCallback(step);
    return () => {
      stop = true;
      el.cancelVideoFrameCallback?.(id);
    };
  }
  var STAMP_BITS = 32;
  var STAMP_COLOURS = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255], [255, 0, 255], [128, 128, 128], [64, 128, 192], [192, 96, 48]];
  var StampReader = class {
    c;
    w = 320;
    h = 8;
    constructor() {
      const canvas = document.createElement("canvas");
      canvas.width = this.w;
      canvas.height = this.h;
      this.c = canvas.getContext("2d", { willReadFrequently: true });
      this.c.imageSmoothingEnabled = false;
    }
    // How far the known colours under the numbers are from what was drawn: the largest error
    // in any channel of each, out of 255.
    colours(source, srcW, srcH) {
      if (!srcW || !srcH) return null;
      const cw = Math.max(Math.floor(srcW / 40), 4);
      const ch = Math.max(Math.floor(srcH / 28), 4);
      const canvas = document.createElement("canvas");
      canvas.width = cw * 2 * STAMP_COLOURS.length;
      canvas.height = ch;
      const c = canvas.getContext("2d", { willReadFrequently: true });
      if (!c) return null;
      try {
        c.drawImage(source, 0, ch, canvas.width, ch, 0, 0, canvas.width, ch);
        const seen = [];
        let error = 0;
        STAMP_COLOURS.forEach((want, i) => {
          const d = c.getImageData(i * cw * 2 + cw, ch >> 1, 1, 1).data;
          seen.push([d[0], d[1], d[2]]);
          for (let k = 0; k < 3; k++) error = Math.max(error, Math.abs(d[k] - want[k]));
        });
        return { error, seen };
      } catch {
        return null;
      }
    }
    read(source, srcW, srcH) {
      if (!srcW || !srcH) return null;
      const cw = Math.max(Math.floor(srcW / 40), 4);
      const ch = Math.max(Math.floor(srcH / 28), 4);
      if (cw * STAMP_BITS > srcW) return null;
      try {
        this.c.drawImage(source, 0, 0, cw * STAMP_BITS, ch, 0, 0, this.w, this.h);
        const d = this.c.getImageData(0, this.h >> 1, this.w, 1).data;
        let bits = 0;
        const cell = this.w / STAMP_BITS;
        for (let i = 0; i < STAMP_BITS; i++) {
          const x = Math.floor((i + 0.5) * cell);
          const luma = d[x * 4] * 0.299 + d[x * 4 + 1] * 0.587 + d[x * 4 + 2] * 0.114;
          bits = bits * 2 + (luma > 128 ? 1 : 0);
        }
        return { seq: Math.floor(bits / 65536) & 65535, input: bits % 65536 };
      } catch {
        return null;
      }
    }
  };

  // web/arrival.ts
  var ArrivalDelay = class {
    best = Infinity;
    bestAt = 0;
    worst = 0;
    note(sentMs, arrivedMs) {
      const d = arrivedMs - sentMs;
      if (d < this.best || arrivedMs - this.bestAt > 1e4) {
        this.best = d;
        this.bestAt = arrivedMs;
      }
      this.worst = Math.max(this.worst, d - this.best);
    }
    take() {
      const w = this.worst;
      this.worst = 0;
      return w;
    }
  };

  // web/watchdog.ts
  var STALL_MS = 1500;
  var STUCK_MS = 5e3;
  var SILENT_MS = 35e3;
  var DISCONNECTED_MS = 8e3;
  var LATE_TICK_MS = 3e3;
  function countFrames(v) {
    if (typeof v.requestVideoFrameCallback === "function") {
      let n = 0, id = 0, stopped = false;
      const tick = () => {
        n++;
        if (!stopped) id = v.requestVideoFrameCallback(tick);
      };
      id = v.requestVideoFrameCallback(tick);
      return { count: () => n, stop: () => {
        stopped = true;
        v.cancelVideoFrameCallback?.(id);
      } };
    }
    return { count: () => v.getVideoPlaybackQuality ? v.getVideoPlaybackQuality().totalVideoFrames : -1, stop: () => {
    } };
  }
  var Watchdog = class {
    timer = 0;
    leaving = 0;
    lastTick = 0;
    shown = -1;
    shownAt = 0;
    bytes = -1;
    bytesAt = 0;
    decoded = -1;
    decodedAt = 0;
    checking = false;
    stalled = false;
    done = false;
    pc;
    count;
    lost;
    onStall;
    ownDecoded;
    // Written out rather than as parameter properties, so plain Node can run its tests.
    constructor(pc, count, lost, onStall, ownDecoded) {
      this.pc = pc;
      this.count = count;
      this.lost = lost;
      this.onStall = onStall;
      this.ownDecoded = ownDecoded;
    }
    start() {
      const now = performance.now();
      this.lastTick = this.shownAt = this.bytesAt = this.decodedAt = now;
      this.timer = window.setInterval(() => this.tick(), 1e3);
    }
    stop() {
      this.done = true;
      clearInterval(this.timer);
      clearTimeout(this.leaving);
    }
    // From the connection's state changes.
    state(st) {
      if (st === "failed" || st === "closed") return this.lost(st);
      clearTimeout(this.leaving);
      if (st === "disconnected") this.leaving = window.setTimeout(() => this.disconnected(), DISCONNECTED_MS);
    }
    // Still disconnected. Pictures still arriving mean it isn't gone at all.
    disconnected() {
      if (this.done || this.pc.connectionState !== "disconnected") return;
      if (performance.now() - this.shownAt < STALL_MS) {
        this.leaving = window.setTimeout(() => this.disconnected(), DISCONNECTED_MS);
        return;
      }
      this.lost("disconnected");
    }
    setStalled(on) {
      if (on === this.stalled) return;
      this.stalled = on;
      this.onStall(on);
    }
    tick() {
      const now = performance.now();
      const late = now - this.lastTick > LATE_TICK_MS;
      this.lastTick = now;
      if (document.hidden || late) {
        this.shownAt = this.bytesAt = this.decodedAt = now;
        return;
      }
      const n = this.count();
      if (n < 0) return;
      if (n !== this.shown) {
        this.shown = n;
        this.shownAt = now;
        this.setStalled(false);
        return;
      }
      if (now - this.shownAt < STALL_MS || this.checking) return;
      this.checking = true;
      void this.pc.getStats().then((report2) => {
        if (this.done) return;
        let bytes = 0, decoded = 0;
        report2.forEach((s) => {
          if (s.type === "inbound-rtp" && s.kind === "video") {
            bytes = s.bytesReceived || 0;
            decoded = s.framesDecoded || 0;
          }
        });
        if (this.ownDecoded) decoded = this.ownDecoded();
        const t = performance.now();
        const first = this.decoded < 0;
        if (bytes !== this.bytes) {
          this.bytes = bytes;
          this.bytesAt = t;
        }
        if (decoded !== this.decoded) {
          this.decoded = decoded;
          this.decodedAt = t;
          if (!first) {
            this.shownAt = t;
            this.setStalled(false);
            return;
          }
        }
        if (first) return;
        this.setStalled(true);
        const arriving = t - this.bytesAt < STALL_MS + 1e3;
        if (arriving && t - this.decodedAt > STUCK_MS) this.lost("decoder stuck");
        else if (t - this.bytesAt > SILENT_MS) this.lost("nothing arriving");
      }).catch(() => {
      }).finally(() => {
        this.checking = false;
      });
    }
  };

  // web/direct.ts
  var hasDirect = () => typeof window.VideoDecoder !== "undefined" && typeof window.EncodedVideoChunk !== "undefined" && typeof RTCRtpReceiver !== "undefined" && "createEncodedStreams" in RTCRtpReceiver.prototype;
  var DirectVideo = class {
    constructor(signal2) {
      this.signal = signal2;
      this.canvas.width = 256;
      this.canvas.height = 224;
      this.ctx = this.canvas.getContext("2d", { alpha: false, desynchronized: true });
    }
    signal;
    canvas = document.createElement("canvas");
    onFrame;
    framesDrawn = 0;
    ctx;
    decoder = null;
    needKey = true;
    closed = false;
    receivedAt = /* @__PURE__ */ new Map();
    lastAsk = 0;
    async start() {
      const VD = window.VideoDecoder;
      const config = { codec: "avc1.42E01F", optimizeForLatency: true, hardwareAcceleration: "prefer-hardware" };
      const ok = await VD.isConfigSupported(config).catch(() => null);
      const use = ok?.supported ? config : { codec: "avc1.42E01F", optimizeForLatency: true };
      this.decoder = new VD({
        output: (f) => this.draw(f),
        error: () => {
          this.needKey = true;
          this.askForKey();
          if (!this.closed) this.restart(use);
        }
      });
      this.decoder.configure(use);
      this.tellServer();
    }
    restart(config) {
      try {
        this.decoder?.close();
      } catch {
      }
      const VD = window.VideoDecoder;
      this.decoder = new VD({ output: (f) => this.draw(f), error: () => {
        this.needKey = true;
        this.askForKey();
      } });
      this.decoder.configure(config);
    }
    // Tells the server that the browser's own requests for keyframes mean nothing now. Its
    // decoder never sees a frame, so it keeps asking.
    tellServer() {
      const b = new ArrayBuffer(1);
      new DataView(b).setUint8(0, TIMING_DIRECT);
      this.signal(b);
    }
    askForKey() {
      const now = performance.now();
      if (now - this.lastAsk < 500) return;
      this.lastAsk = now;
      const b = new ArrayBuffer(1);
      new DataView(b).setUint8(0, TIMING_KEYFRAME);
      this.signal(b);
    }
    // Takes whole frames from the receiver for as long as there are any.
    async pump(readable) {
      const reader2 = readable.getReader();
      for (; ; ) {
        const { value: frame, done } = await reader2.read();
        if (done || this.closed) return;
        const key = frame.type === "key";
        if (this.needKey && !key) {
          this.askForKey();
          continue;
        }
        if (!this.decoder || this.decoder.state !== "configured") continue;
        if (this.decoder.decodeQueueSize > 2 && !key) {
          this.needKey = true;
          this.askForKey();
          continue;
        }
        this.needKey = false;
        const rtp = frame.timestamp >>> 0;
        this.receivedAt.set(rtp, performance.now());
        if (this.receivedAt.size > 16) this.receivedAt.delete(this.receivedAt.keys().next().value);
        const Chunk = window.EncodedVideoChunk;
        this.decoder.decode(new Chunk({ type: key ? "key" : "delta", timestamp: rtp, data: frame.data }));
      }
    }
    draw(f) {
      if (this.canvas.width !== f.displayWidth || this.canvas.height !== f.displayHeight) {
        this.canvas.width = f.displayWidth;
        this.canvas.height = f.displayHeight;
      }
      this.ctx.drawImage(f, 0, 0);
      const rtp = f.timestamp >>> 0;
      f.close();
      this.framesDrawn++;
      const received = this.receivedAt.get(rtp);
      this.receivedAt.delete(rtp);
      this.onFrame?.({ rtp, received: received ?? performance.now(), drawn: performance.now() });
    }
    close() {
      this.closed = true;
      try {
        this.decoder?.close();
      } catch {
      }
    }
  };

  // web/sound.ts
  var MSG_PCM = 3;
  var MSG_OPUS = 18;
  var OPUS = { codec: "opus", sampleRate: 48e3, numberOfChannels: 2 };
  async function canOpus() {
    const AD = window.AudioDecoder;
    if (!AD) return false;
    const r = await AD.isConfigSupported(OPUS).catch(() => null);
    return !!r?.supported;
  }
  var Sound = class {
    /** The browser let the sound start, or stopped it. */
    onChange;
    audio = null;
    at = 0;
    gain = null;
    volume = 1;
    muted = false;
    hold = 0;
    opus = null;
    /** Says whether Opus can be taken, and makes ready for it. */
    async ready() {
      if (this.opus?.state === "configured") return true;
      if (!await canOpus()) return false;
      const AD = window.AudioDecoder;
      this.opus = new AD({
        output: (a) => {
          const n = a.numberOfFrames;
          const l = new Float32Array(n), r = new Float32Array(n);
          a.copyTo(l, { planeIndex: 0, format: "f32-planar" });
          a.copyTo(r, { planeIndex: a.numberOfChannels > 1 ? 1 : 0, format: "f32-planar" });
          const rate = a.sampleRate;
          a.close();
          this.play(l, r, rate);
        },
        error: () => {
          this.opus = null;
        }
      });
      this.opus.configure(OPUS);
      return true;
    }
    /** Plays one message. */
    take(data) {
      if (data.byteLength < 6) return;
      const kind = new Uint8Array(data, 0, 1)[0];
      if (kind === MSG_OPUS) this.packet(data);
      else if (kind === MSG_PCM) this.samples(data);
    }
    packet(data) {
      if (this.opus?.state !== "configured") return;
      const ts = new DataView(data).getUint32(1, true);
      const Chunk = window.EncodedAudioChunk;
      this.opus.decode(new Chunk({ type: "key", timestamp: Math.round(ts * 1e6 / 48e3), data: new Uint8Array(data, 5) }));
    }
    samples(data) {
      const rate = new DataView(data).getUint32(1, true);
      const n = Math.floor((data.byteLength - 5) / 4);
      const l = new Float32Array(n), r = new Float32Array(n);
      const v = new DataView(data, 5);
      for (let i = 0; i < n; i++) {
        l[i] = v.getInt16(i * 4, true) / 32768;
        r[i] = v.getInt16(i * 4 + 2, true) / 32768;
      }
      this.play(l, r, rate);
    }
    // Sound is scheduled in small pieces. Falling too far behind means skipping
    // ahead instead of letting delay grow.
    play(l, r, rate) {
      const n = l.length;
      if (n === 0 || rate < 3e3 || rate > 384e3) return;
      const audio = this.context();
      if (!audio || audio.state !== "running") return;
      const buf = audio.createBuffer(2, n, rate);
      buf.copyToChannel(l, 0);
      buf.copyToChannel(r, 1);
      const now = audio.currentTime;
      const lead = 0.03 + this.hold;
      if (this.at < now) this.at = now + lead;
      if (this.at > now + 0.25 + this.hold) this.at = now + lead;
      if (!this.gain) {
        this.gain = audio.createGain();
        this.gain.connect(audio.destination);
        this.applyVolume();
      }
      const src = audio.createBufferSource();
      src.buffer = buf;
      src.connect(this.gain);
      src.start(this.at);
      this.at += n / rate;
    }
    context() {
      if (!this.audio) {
        try {
          this.audio = new AudioContext({ latencyHint: "interactive" });
        } catch {
          return null;
        }
        this.audio.onstatechange = () => this.onChange?.();
      }
      return this.audio;
    }
    /** Whether sound that arrives now would be played. */
    get running() {
      return this.audio?.state === "running";
    }
    needsUnmute() {
      return !this.muted && !this.running;
    }
    /** Starts the sound, or asks the browser to: it may wait for a press on the page. */
    unmute() {
      void this.context()?.resume().catch(() => {
      });
    }
    /** Leaves the browser nothing to do until `unmute`. */
    rest() {
      if (this.running) void this.audio.suspend().catch(() => {
      });
    }
    setVolume(volume, muted) {
      this.volume = Math.max(0, Math.min(1, volume));
      this.muted = muted;
      this.applyVolume();
    }
    applyVolume() {
      if (this.gain) this.gain.gain.value = this.muted ? 0 : this.volume;
    }
    /** How many seconds of sound to hold back, against crackling on a poor connection. */
    setHold(seconds) {
      this.hold = seconds;
    }
    close() {
      this.onChange = void 0;
      try {
        this.opus?.close();
      } catch {
      }
      this.opus = null;
      void this.audio?.close().catch(() => {
      });
      this.audio = null;
      this.gain = null;
    }
  };

  // web/transport.ts
  var AUDIO_HOLD = { lowest: 0, balanced: 0.06, smooth: 0.15 };
  var TimingLink = class {
    constructor(out) {
      this.out = out;
    }
    out;
    meter = null;
    timer = 0;
    count = 0;
    start(meter) {
      this.meter = meter;
      this.stop();
      const sub = new ArrayBuffer(2);
      new DataView(sub).setUint8(0, TIMING_SUBSCRIBE);
      new DataView(sub).setUint8(1, meter ? 1 : 0);
      this.out(sub);
      if (!meter) return;
      this.count = 0;
      const tick = () => {
        if (!this.meter) return;
        this.out(this.meter.clock.ping());
        this.timer = window.setTimeout(tick, ++this.count < 20 ? 50 : 1e3);
      };
      tick();
    }
    stop() {
      clearTimeout(this.timer);
    }
    incoming(b) {
      this.meter?.message(b);
    }
    setLatency(mode) {
      const b = new ArrayBuffer(2);
      new DataView(b).setUint8(0, TIMING_LATENCY);
      new DataView(b).setUint8(1, mode === "balanced" ? 1 : mode === "steady" ? 2 : 0);
      this.out(b);
    }
    shift(ms) {
      const b = new ArrayBuffer(3);
      new DataView(b).setUint8(0, TIMING_SHIFT);
      new DataView(b).setInt16(1, Math.max(-32e3, Math.min(32e3, Math.round(ms * 10))), true);
      this.out(b);
    }
  };
  async function answerFor(signal2, sdp) {
    return (await signal2.stream({ ...signal2.hello(), watch: true }, sdp)).sdp;
  }
  var Said = class {
    constructor(out) {
      this.out = out;
    }
    out;
    early = [];
    say(msg) {
      const s = JSON.stringify(msg);
      const send = this.out();
      if (send) send(s);
      else if (this.early.length < 16) this.early.push(s);
    }
    opened() {
      const send = this.out();
      if (!send) return;
      for (const s of this.early.splice(0)) send(s);
    }
  };
  function make(kind, signal2) {
    if (kind === "webrtc") return new WebRTCTransport(signal2);
    if (kind === "webrtc-direct") return new DirectTransport(signal2);
    return new WSTransport(signal2, kind);
  }
  var FIRST_FRAME_MS = 12e3;
  var WebRTCTransport = class {
    constructor(signal2) {
      this.signal = signal2;
      const v = document.createElement("video");
      v.playsInline = true;
      v.autoplay = true;
      v.setAttribute("playsinline", "");
      v.disablePictureInPicture = true;
      this.element = v;
    }
    signal;
    kind = "webrtc";
    element;
    onEvent;
    onLost;
    onWaiting;
    pc = null;
    input = null;
    muted = false;
    userMuted = false;
    audioRx = null;
    hold = 0;
    prev = null;
    closed = false;
    timingDc = null;
    link = new TimingLink((b) => {
      if (this.timingDc?.readyState === "open") {
        try {
          this.timingDc.send(b);
        } catch {
        }
      }
    });
    wanted = null;
    unwatch = null;
    latency = "auto";
    unlock = null;
    lock = null;
    // what's moving the frames, for the test page to look at
    onStall;
    watchdog = null;
    frames = null;
    gone = false;
    async connect() {
      const pc = new RTCPeerConnection();
      this.pc = pc;
      const stream = new MediaStream();
      this.element.srcObject = stream;
      pc.ontrack = (e) => {
        stream.addTrack(e.track);
        const r = e.receiver;
        if ("playoutDelayHint" in r) r.playoutDelayHint = 0;
        if ("jitterBufferTarget" in r) r.jitterBufferTarget = 0;
        if (e.track.kind === "audio") {
          this.audioRx = e.receiver;
          this.applyHold();
        }
      };
      pc.addTransceiver("video", { direction: "recvonly" });
      pc.addTransceiver("audio", { direction: "recvonly" });
      this.input = pc.createDataChannel("input", { ordered: false, maxRetransmits: 0 });
      this.input.binaryType = "arraybuffer";
      const events = pc.createDataChannel("events");
      events.onmessage = (m) => {
        try {
          this.onEvent?.(JSON.parse(m.data));
        } catch {
        }
      };
      this.said = new Said(() => events.readyState === "open" ? (s) => events.send(s) : null);
      events.onopen = () => this.said?.opened();
      const timing = pc.createDataChannel("timing", { ordered: false, maxRetransmits: 0 });
      timing.binaryType = "arraybuffer";
      timing.onmessage = (m) => {
        if (m.data instanceof ArrayBuffer) this.link.incoming(m.data);
      };
      timing.onopen = () => {
        if (this.wanted) this.measure(this.wanted);
        this.setLatency(this.latency);
      };
      this.timingDc = timing;
      this.frames = countFrames(this.element);
      const watchdog = new Watchdog(pc, this.frames.count, (why) => this.lost(why), (on) => this.onStall?.(on));
      this.watchdog = watchdog;
      pc.onconnectionstatechange = () => watchdog.state(pc.connectionState);
      const offer = await pc.createOffer();
      await pc.setLocalDescription(offer);
      await gathered(pc, 1500);
      const answer = await answerFor(this.signal, pc.localDescription.sdp);
      await pc.setRemoteDescription({ type: "answer", sdp: answer });
      const playing = this.play();
      this.onWaiting?.();
      await Promise.race([firstFrame(this.element, FIRST_FRAME_MS), connectionFails(pc)]);
      await playing;
      if (this.gone) throw new Error(`the connection went while starting (${this.goneWhy})`);
      if (!this.closed) watchdog.start();
    }
    said = null;
    control(msg) {
      this.said?.say(msg);
    }
    goneWhy = "";
    lost(why) {
      if (this.closed || this.gone) return;
      this.gone = true;
      this.goneWhy = why;
      this.onLost?.(why);
    }
    async play() {
      try {
        await this.element.play();
      } catch {
        this.muted = true;
        this.element.muted = true;
        try {
          await this.element.play();
        } catch {
        }
      }
    }
    needsUnmute() {
      return this.muted && !this.userMuted;
    }
    unmute() {
      this.muted = false;
      this.element.muted = this.userMuted;
      void this.element.play().catch(() => {
      });
    }
    setVolume(volume, muted) {
      this.userMuted = muted;
      this.element.volume = Math.max(0, Math.min(1, volume));
      this.element.muted = muted || this.muted;
    }
    setAudioBuffer(b) {
      this.hold = AUDIO_HOLD[b] ?? 0;
      this.applyHold();
    }
    applyHold() {
      const r = this.audioRx;
      if (r && "jitterBufferTarget" in r) r.jitterBufferTarget = this.hold * 1e3;
    }
    captureStream() {
      return this.element.srcObject;
    }
    send(msg) {
      if (this.input?.readyState === "open") {
        try {
          this.input.send(msg);
        } catch {
        }
      }
    }
    close() {
      this.closed = true;
      this.link.stop();
      this.unwatch?.();
      this.unlock?.();
      this.watchdog?.stop();
      this.frames?.stop();
      this.pc?.close();
      this.element.srcObject = null;
    }
    measure(meter) {
      this.wanted = meter;
      this.unwatch?.();
      this.unwatch = meter ? watchVideo(this.element, (p) => meter.shown(p)) : null;
      if (this.timingDc?.readyState === "open" || !meter) this.link.start(meter);
    }
    // Says how to trade speed against steadiness. Fastest and balanced also land frames just
    // before the display wants them. Both hold good for the rest of the connection.
    setLatency(mode) {
      this.latency = mode;
      if (this.timingDc?.readyState !== "open") return;
      this.unlock?.();
      this.unlock = null;
      if (mode === "steady") {
        this.link.setLatency("steady");
        return;
      }
      let now = mode === "balanced" ? "balanced" : "fastest";
      this.link.setLatency(now);
      const margin = () => now === "fastest" ? 3 : 6;
      const lock = new PhaseLock((ms) => this.link.shift(ms), margin());
      this.lock = lock;
      const auto = mode === "auto" ? new SteadinessWatch((uneven) => {
        const next = uneven ? "balanced" : "fastest";
        if (next === now) return;
        now = next;
        lock.margin = margin();
        this.link.setLatency(next);
      }) : null;
      this.unlock = watchVideo(this.element, (p) => {
        lock.shown(p);
        auto?.shown(p);
      });
    }
    async stats() {
      const out = {};
      if (!this.pc) return out;
      const report2 = await this.pc.getStats();
      const codecs = /* @__PURE__ */ new Map();
      report2.forEach((s) => {
        if (s.type === "codec") codecs.set(s.id, s.mimeType);
      });
      report2.forEach((s) => {
        if (s.type === "inbound-rtp" && s.kind === "video") {
          out.lost = s.packetsLost;
          out.dropped = s.framesDropped;
          out.jitterMs = s.jitter != null ? Math.round(s.jitter * 1e3) : void 0;
          out.codec = codecs.get(s.codecId)?.replace("video/", "");
          if (s.framesDecoded && s.totalDecodeTime) out.decodeMs = Math.round(s.totalDecodeTime / s.framesDecoded * 1e3 * 10) / 10;
          const now = s.timestamp;
          if (this.prev && now > this.prev.t) {
            const dt = (now - this.prev.t) / 1e3;
            out.kbps = Math.round((s.bytesReceived - this.prev.bytes) * 8 / 1e3 / dt);
            out.fps = Math.round((s.framesDecoded - this.prev.frames) / dt);
          }
          this.prev = { t: now, bytes: s.bytesReceived, frames: s.framesDecoded };
        }
        if (s.type === "candidate-pair" && s.nominated && s.currentRoundTripTime != null) out.rttMs = Math.round(s.currentRoundTripTime * 1e3);
      });
      return out;
    }
  };
  var DirectTransport = class {
    constructor(signal2) {
      this.signal = signal2;
      this.video = new DirectVideo((b) => {
        if (this.timingDc?.readyState === "open") {
          try {
            this.timingDc.send(b);
          } catch {
          }
        }
      });
      this.element = this.video.canvas;
      this.video.onFrame = (f) => this.meter?.shown({ rtp: f.rtp, received: f.received, presented: f.drawn, displayAt: f.drawn });
    }
    signal;
    kind = "webrtc-direct";
    element;
    onEvent;
    onLost;
    onWaiting;
    pc = null;
    input = null;
    timingDc = null;
    link = new TimingLink((b) => {
      if (this.timingDc?.readyState === "open") {
        try {
          this.timingDc.send(b);
        } catch {
        }
      }
    });
    said = null;
    control(msg) {
      this.said?.say(msg);
    }
    video;
    sound = document.createElement("audio");
    muted = false;
    userMuted = false;
    closed = false;
    gone = false;
    meter = null;
    watchdog = null;
    onStall;
    prev = null;
    async connect() {
      if (!hasDirect()) throw new Error("this browser cannot take frames as they arrive");
      await this.video.start();
      const pc = new RTCPeerConnection({ encodedInsertableStreams: true });
      this.pc = pc;
      const sound = new MediaStream();
      this.sound.srcObject = sound;
      this.sound.autoplay = true;
      pc.ontrack = (e) => {
        const r = e.receiver;
        const { readable, writable } = r.createEncodedStreams();
        if (e.track.kind === "video") {
          void this.video.pump(readable).catch(() => this.lost("decoder"));
          return;
        }
        if ("jitterBufferTarget" in r) r.jitterBufferTarget = 0;
        void readable.pipeTo(writable).catch(() => {
        });
        sound.addTrack(e.track);
      };
      pc.addTransceiver("video", { direction: "recvonly" });
      pc.addTransceiver("audio", { direction: "recvonly" });
      this.input = pc.createDataChannel("input", { ordered: false, maxRetransmits: 0 });
      this.input.binaryType = "arraybuffer";
      const events = pc.createDataChannel("events");
      events.onmessage = (m) => {
        try {
          this.onEvent?.(JSON.parse(m.data));
        } catch {
        }
      };
      this.said = new Said(() => events.readyState === "open" ? (s) => events.send(s) : null);
      events.onopen = () => this.said?.opened();
      const timing = pc.createDataChannel("timing", { ordered: false, maxRetransmits: 0 });
      timing.binaryType = "arraybuffer";
      timing.onmessage = (m) => {
        if (m.data instanceof ArrayBuffer) this.link.incoming(m.data);
      };
      timing.onopen = () => {
        this.video.tellServer();
        if (this.meter) this.link.start(this.meter);
      };
      this.timingDc = timing;
      const drawn = () => this.video.framesDrawn;
      const watchdog = new Watchdog(pc, drawn, (why) => this.lost(why), (on) => this.onStall?.(on), drawn);
      this.watchdog = watchdog;
      pc.onconnectionstatechange = () => watchdog.state(pc.connectionState);
      const offer = await pc.createOffer();
      await pc.setLocalDescription(offer);
      await gathered(pc, 1500);
      const answer = await answerFor(this.signal, pc.localDescription.sdp);
      await pc.setRemoteDescription({ type: "answer", sdp: answer });
      void this.sound.play().catch(() => {
        this.muted = true;
      });
      this.onWaiting?.();
      const start = performance.now();
      while (this.video.framesDrawn === 0) {
        if (performance.now() - start > FIRST_FRAME_MS) throw new Error("no picture arrived");
        await new Promise((r) => setTimeout(r, 20));
      }
      if (this.gone) throw new Error(`the connection went while starting (${this.goneWhy})`);
      if (!this.closed) watchdog.start();
    }
    goneWhy = "";
    lost(why) {
      if (this.closed || this.gone) return;
      this.gone = true;
      this.goneWhy = why;
      this.onLost?.(why);
    }
    send(msg) {
      if (this.input?.readyState === "open") {
        try {
          this.input.send(msg);
        } catch {
        }
      }
    }
    close() {
      this.closed = true;
      this.link.stop();
      this.watchdog?.stop();
      this.video.close();
      this.pc?.close();
      this.sound.srcObject = null;
    }
    measure(meter) {
      this.meter = meter;
      if (this.timingDc?.readyState === "open" || !meter) this.link.start(meter);
    }
    // There's no buffer here to choose the size of.
    setLatency(_mode) {
    }
    needsUnmute() {
      return this.muted && !this.userMuted;
    }
    unmute() {
      this.muted = false;
      this.sound.muted = this.userMuted;
      void this.sound.play().catch(() => {
      });
    }
    setVolume(volume, muted) {
      this.userMuted = muted;
      this.sound.volume = Math.max(0, Math.min(1, volume));
      this.sound.muted = muted;
    }
    setAudioBuffer(_b) {
    }
    captureStream() {
      return this.element.captureStream?.(30) || null;
    }
    async stats() {
      const out = { codec: "H264" };
      if (!this.pc) return out;
      const report2 = await this.pc.getStats();
      report2.forEach((s) => {
        if (s.type === "inbound-rtp" && s.kind === "video") {
          out.lost = s.packetsLost;
          out.jitterMs = s.jitter != null ? Math.round(s.jitter * 1e3) : void 0;
          const now = s.timestamp;
          if (this.prev && now > this.prev.t) {
            const dt = (now - this.prev.t) / 1e3;
            out.kbps = Math.round((s.bytesReceived - this.prev.bytes) * 8 / 1e3 / dt);
            out.fps = Math.round((this.video.framesDrawn - this.prev.frames) / dt);
          }
          this.prev = { t: now, bytes: s.bytesReceived, frames: this.video.framesDrawn };
        }
        if (s.type === "candidate-pair" && s.nominated && s.currentRoundTripTime != null) out.rttMs = Math.round(s.currentRoundTripTime * 1e3);
      });
      return out;
    }
  };
  function whenShown(el, shown, maxMs = 1e3) {
    if (el.tagName !== "VIDEO") {
      shown();
      return () => {
      };
    }
    const v = el;
    let done = false, raf = 0, vfc = 0;
    const stop = () => {
      done = true;
      clearTimeout(timer);
      cancelAnimationFrame(raf);
      if (vfc) v.cancelVideoFrameCallback?.(vfc);
    };
    const finish = () => {
      if (done) return;
      stop();
      shown();
    };
    const timer = window.setTimeout(finish, maxMs);
    if (v.requestVideoFrameCallback) vfc = v.requestVideoFrameCallback(finish);
    const twice = () => {
      raf = requestAnimationFrame(() => {
        raf = requestAnimationFrame(() => {
          if (v.readyState >= 2) finish();
          else twice();
        });
      });
    };
    twice();
    return stop;
  }
  function gathered(pc, maxMs) {
    return new Promise((resolve) => {
      if (pc.iceGatheringState === "complete") return resolve();
      const done = () => {
        if (pc.iceGatheringState === "complete") resolve();
      };
      pc.addEventListener("icegatheringstatechange", done);
      setTimeout(resolve, maxMs);
    });
  }
  function connectionFails(pc) {
    return new Promise((_, reject) => {
      const check = () => {
        if (pc.connectionState === "failed" || pc.iceConnectionState === "failed") {
          pc.removeEventListener("connectionstatechange", check);
          pc.removeEventListener("iceconnectionstatechange", check);
          reject(new Error("the connection to the server couldn\u2019t get through"));
        }
      };
      pc.addEventListener("connectionstatechange", check);
      pc.addEventListener("iceconnectionstatechange", check);
      check();
    });
  }
  function firstFrame(v, ms) {
    return new Promise((resolve, reject) => {
      const t = setTimeout(() => {
        clearInterval(iv);
        reject(new Error("no picture arrived"));
      }, ms);
      const iv = setInterval(() => {
        if (v.videoWidth > 0) {
          clearTimeout(t);
          clearInterval(iv);
          resolve();
        }
      }, 50);
    });
  }
  var MSG_JPEG = 2;
  var MSG_VIDEO = 17;
  var REPORT_MS = 500;
  var WSTransport = class {
    constructor(signal2, kind) {
      this.signal = signal2;
      this.kind = kind;
      this.element = document.createElement("canvas");
      this.element.width = 256;
      this.element.height = 224;
      this.ctx = this.element.getContext("2d", { alpha: false, desynchronized: true });
    }
    signal;
    kind;
    element;
    onEvent;
    onLost;
    onWaiting;
    ws = null;
    ctx;
    decoder = null;
    sound = new Sound();
    frames = 0;
    bytes = 0;
    statT = performance.now();
    ts = 0;
    needKey = true;
    first = null;
    closed = false;
    drawing = false;
    // JPEG: the newest image wins
    meter = null;
    link = new TimingLink((b) => {
      if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(b);
    });
    delay = new ArrivalDelay();
    reportTimer = 0;
    info = null;
    async connect() {
      const open = this.signal.openSocket;
      if (!open) throw new Error("this game has no WebSocket to connect to");
      if (this.kind === "ws-h264") await this.makeDecoder();
      const opus = await this.sound.ready();
      const ws = await open();
      await new Promise((resolve, reject) => {
        const t = setTimeout(() => reject(new Error("no picture arrived")), FIRST_FRAME_MS);
        this.first = () => {
          clearTimeout(t);
          resolve();
        };
        ws.binaryType = "arraybuffer";
        this.ws = ws;
        const opened = () => {
          const hello = { ...this.signal.hello(), type: "hello", watch: true, video: [this.kind === "ws-h264" ? "h264" : "jpeg"], audio: opus ? ["opus", "pcm"] : ["pcm"] };
          ws.send(JSON.stringify(hello));
          this.reportTimer = window.setInterval(() => this.report(), REPORT_MS);
          this.onWaiting?.();
        };
        ws.onopen = opened;
        if (ws.readyState === WebSocket.OPEN) opened();
        ws.onmessage = (m) => this.message(m.data);
        ws.onerror = () => {
          clearTimeout(t);
          reject(new Error("the connection failed"));
        };
        ws.onclose = (e) => {
          if (!this.closed) this.onLost?.(`closed (${e.code})`);
        };
      });
    }
    async makeDecoder() {
      const VD = window.VideoDecoder;
      const config = { codec: "avc1.42E01F", optimizeForLatency: true };
      const support = await VD.isConfigSupported(config).catch(() => null);
      if (!support?.supported) throw new Error("this browser cannot decode H.264 here");
      this.decoder = new VD({
        output: (f) => {
          if (this.element.width !== f.displayWidth || this.element.height !== f.displayHeight) {
            this.element.width = f.displayWidth;
            this.element.height = f.displayHeight;
          }
          this.ctx.drawImage(f, 0, 0);
          if (this.meter) {
            const now = performance.now();
            this.meter.shown({ seq: f.timestamp, presented: now, displayAt: now });
          }
          f.close();
          this.frames++;
          this.first?.();
          this.first = null;
        },
        error: () => {
          this.needKey = true;
          if (!this.closed) void this.remake();
        }
      });
      this.decoder.configure(config);
    }
    async remake() {
      try {
        this.decoder?.close();
      } catch {
      }
      await this.makeDecoder().catch(() => this.onLost?.("decoder"));
    }
    message(data) {
      if (typeof data === "string") {
        try {
          const e = JSON.parse(data);
          if (e.type === "stream") this.info = e;
          this.onEvent?.(e);
        } catch {
        }
        return;
      }
      const b = new Uint8Array(data);
      this.bytes += b.length;
      if (b[0] >= 240) {
        if (b[0] === 244) this.nextSeq = new DataView(data).getUint32(2, true);
        this.link.incoming(data);
        return;
      }
      switch (b[0]) {
        case MSG_VIDEO: {
          const v = new DataView(data);
          this.delay.note(v.getUint32(6, true) / 90, performance.now());
          this.h264(b);
          break;
        }
        case MSG_OPUS:
        case MSG_PCM:
          this.sound.take(data);
          break;
        case MSG_JPEG:
          this.jpeg(b);
          break;
      }
    }
    // Says how late frames are arriving, which the server takes as WebRTC's reports.
    report() {
      if (this.ws?.readyState !== WebSocket.OPEN) return;
      const d = this.delay.take();
      if (d > 0) this.ws.send(JSON.stringify({ type: "report", delayMs: Math.round(d) }));
    }
    control(msg) {
      if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify(msg));
    }
    // A frame: u8 flags (bit 0: keyframe), u32 frame number, u32 90 kHz timestamp, then Annex B.
    h264(b) {
      const key = (b[1] & 1) === 1;
      if (this.needKey && !key) return;
      if (!this.decoder || this.decoder.state !== "configured") return;
      if (this.decoder.decodeQueueSize > 3 && !key) {
        this.needKey = true;
        return;
      }
      this.needKey = false;
      const Chunk = window.EncodedVideoChunk;
      this.ts += 16667;
      this.decoder.decode(new Chunk({ type: key ? "key" : "delta", timestamp: this.meter ? this.nextSeq : this.ts, data: b.subarray(10) }));
    }
    nextSeq = 0;
    measure(meter) {
      this.meter = meter;
      this.link.start(meter);
    }
    setLatency(mode) {
      this.link.setLatency(mode);
    }
    jpeg(b) {
      if (this.drawing) return;
      this.drawing = true;
      const seq = this.nextSeq;
      const blob = new Blob([b.subarray(1)], { type: "image/jpeg" });
      createImageBitmap(blob).then((img) => {
        if (this.element.width !== img.width || this.element.height !== img.height) {
          this.element.width = img.width;
          this.element.height = img.height;
        }
        this.ctx.drawImage(img, 0, 0);
        img.close();
        if (this.meter) {
          const now = performance.now();
          this.meter.shown({ seq, presented: now, displayAt: now });
        }
        this.frames++;
        this.first?.();
        this.first = null;
      }).catch(() => {
      }).finally(() => {
        this.drawing = false;
      });
    }
    needsUnmute() {
      return this.sound.needsUnmute();
    }
    unmute() {
      this.sound.unmute();
    }
    setVolume(volume, muted) {
      this.sound.setVolume(volume, muted);
    }
    setAudioBuffer(b) {
      this.sound.setHold(AUDIO_HOLD[b] ?? 0);
    }
    captureStream() {
      return this.element.captureStream?.(30) || null;
    }
    send(msg) {
      if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(msg);
    }
    close() {
      this.closed = true;
      this.link.stop();
      window.clearInterval(this.reportTimer);
      this.ws?.close();
      try {
        this.decoder?.close();
      } catch {
      }
      this.sound.close();
    }
    async stats() {
      const now = performance.now();
      const dt = (now - this.statT) / 1e3;
      const out = dt > 0 ? { fps: Math.round(this.frames / dt), kbps: Math.round(this.bytes * 8 / 1e3 / dt), codec: this.kind === "ws-h264" ? "H264" : "JPEG" } : {};
      this.frames = 0;
      this.bytes = 0;
      this.statT = now;
      return out;
    }
  };

  // crates/wittyplay-probe/page/probe.ts
  var q = new URLSearchParams(location.search);
  var setup = {
    seconds: Number(q.get("seconds") || 30),
    kind: q.get("kind") || "webrtc",
    pressMs: Number(q.get("pressMs") || 250),
    label: q.get("label") || "",
    every: Number(q.get("every") || 0),
    // post what's been seen this often, for a long run
    latency: q.get("latency"),
    // How a new stream's picture replaces the old: as the player does now, or "0.3.4", as it did
    // up to then, to compare the two.
    swap: q.get("swap") || "player",
    reconnectEvery: Number(q.get("reconnectEvery") || 0)
    // seconds; connects again this often, for testing the swap
  };
  var say = (s) => {
    const e = document.getElementById("status");
    if (e) e.textContent = s;
  };
  var round = (n) => Math.round(n * 100) / 100;
  var sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  var post = (path, o) => fetch(path, { method: "POST", body: JSON.stringify(o) });
  var summary = (s) => ({ p50: round(s.median), p95: round(s.p95), n: s.count });
  var signal = {
    stream: async (hello, sdp) => {
      const r = await fetch("/stream", { method: "POST", body: JSON.stringify({ hello, sdp }) });
      if (!r.ok) throw new Error(await r.text());
      return r.json();
    },
    streamUrl: () => `ws://${location.host}/stream`,
    hello: () => ({ v: 2, app: "wittyplay-probe", device: "probe", seats: [0] })
  };
  var Window = class {
    meter = new LatencyMeter();
    glass = new Series(1e5);
    photon = new Series(1e5);
    handed = new Series(1e5);
    gaps = new Series(1e5);
    misfiled = {};
    waitTrace = [];
    bad = 0;
    dark = 0;
    // frames decoded black after a picture had been seen
    darkRuns = 0;
    read = 0;
    skipped = 0;
    out = 0;
    presses = 0;
  };
  var current = null;
  var win = new Window();
  var meterShared = win.meter;
  var lostAt = 0;
  var recoveries = [];
  var dropWhy = {};
  var totalFrames = 0;
  var lastFrameSeq = 0;
  var reconnecting = false;
  var forced = 0;
  async function connect(first) {
    const t = make(setup.kind, signal);
    t.onStall = (on) => {
      const w = window;
      w.__stalls = (w.__stalls || 0) + (on ? 1 : 0);
      w.__stalledNow = on;
    };
    t.onLost = (why) => {
      if (current !== t || reconnecting) return;
      dropWhy[why] = (dropWhy[why] || 0) + 1;
      lostAt = performance.now();
      void reconnect();
    };
    await t.connect();
    const old = current;
    current = t;
    t.unmute();
    t.setVolume(0, true);
    if (setup.latency) t.setLatency(setup.latency);
    const stage = document.getElementById("stage");
    if (setup.swap === "0.3.4" && old) {
      old.close();
      await new Promise((r) => requestAnimationFrame(() => setTimeout(r, 0)));
      stage.replaceChildren(t.element);
    } else {
      stage.prepend(t.element);
      if (old) whenShown(t.element, () => {
        old.element.remove();
        old.close();
      });
    }
    t.measure(meterShared);
    watch(t);
    if (lostAt) {
      recoveries.push(round(performance.now() - lostAt));
      lostAt = 0;
    }
    if (first) say("warming up");
  }
  async function reconnect() {
    reconnecting = true;
    for (let i = 0; i < 30; i++) {
      try {
        await connect(false);
        reconnecting = false;
        return;
      } catch {
        await sleep(1e3);
      }
    }
    reconnecting = false;
    await post("/results", { error: "it never came back" });
  }
  var reader = new StampReader();
  var Darkness = class {
    c;
    lit = false;
    inRun = false;
    constructor() {
      const canvas = document.createElement("canvas");
      canvas.width = 16;
      canvas.height = 16;
      this.c = canvas.getContext("2d", { willReadFrequently: true });
    }
    check(source, w, h, win2) {
      if (!w || !h) return;
      try {
        this.c.drawImage(source, w / 4, h / 4, w / 2, h / 2, 0, 0, 16, 16);
        const d = this.c.getImageData(0, 0, 16, 16).data;
        let sum = 0;
        for (let i = 0; i < d.length; i += 4) sum += 0.299 * d[i] + 0.587 * d[i + 1] + 0.114 * d[i + 2];
        const dark = sum / 256 < 12;
        if (!dark) {
          this.lit = true;
          this.inRun = false;
          return;
        }
        if (!this.lit) return;
        win2.dark++;
        if (!this.inRun) win2.darkRuns++;
        this.inRun = true;
      } catch {
      }
    }
  };
  var darkness = new Darkness();
  var pressedAt = /* @__PURE__ */ new Map();
  var later = /* @__PURE__ */ new Map();
  var unwatch = null;
  var lastSeq = -1;
  var seenInput = 0;
  var lastShown = 0;
  var traceWaits = [];
  function settle() {
    for (const [seq, p] of later) {
      const r = win.meter.bySequence(seq);
      if (!r) {
        if (later.size > 64) later.delete(seq);
        continue;
      }
      later.delete(seq);
      win.glass.add(p.displayAt - r.runEnd);
      win.handed.add(p.presented - r.runEnd);
      if (p.rtp != null) {
        const byTime = win.meter.byRtp(p.rtp);
        if (byTime) {
          const k = String(byTime.seq - r.seq | 0);
          win.misfiled[k] = (win.misfiled[k] || 0) + 1;
        }
      }
    }
  }
  function watch(t) {
    unwatch?.();
    const v = t.element;
    const seen = (p) => {
      totalFrames++;
      if (lastShown) win.gaps.add(p.presented - lastShown);
      lastShown = p.presented;
      traceWaits.push(p.displayAt - p.presented);
      if (traceWaits.length >= 30) {
        traceWaits.sort((a, b) => a - b);
        win.waitTrace.push(round(traceWaits[15]));
        traceWaits = [];
      }
      const size = v.videoWidth ? [v.videoWidth, v.videoHeight] : [v.width, v.height];
      darkness.check(v, size[0], size[1], win);
      const s = reader.read(v, size[0], size[1]);
      if (!s) {
        win.bad++;
        return;
      }
      win.read++;
      if (lastSeq >= 0) {
        const d = s.seq - lastSeq & 65535;
        if (d > 1e3 || d === 0) win.out++;
        else if (d > 1) win.skipped += d - 1;
      }
      lastSeq = s.seq;
      lastFrameSeq = s.seq;
      later.set(s.seq, p);
      settle();
      if (s.input !== seenInput) {
        seenInput = s.input;
        const at = pressedAt.get(s.input);
        if (at != null) {
          win.photon.add(p.displayAt - at);
          pressedAt.delete(s.input);
        }
      }
    };
    if (v.tagName === "VIDEO") {
      unwatch = watchVideo(v, seen);
      return;
    }
    const direct = t.video;
    if (direct) {
      const inner = direct.onFrame;
      direct.onFrame = (f) => {
        inner?.(f);
        seen({ rtp: f.rtp, received: f.received, presented: f.drawn, displayAt: f.drawn });
      };
      unwatch = () => {
        direct.onFrame = inner;
      };
    }
  }
  function startPressing() {
    const msg = new Uint8Array(17);
    const view = new DataView(msg.buffer);
    let held = false;
    const press = () => {
      held = !held;
      view.setUint16(1, held ? 1 << 8 : 0, true);
      const at = performance.now();
      const seq = meterShared.press(at);
      view.setUint32(13, seq, true);
      pressedAt.set(seq & 65535, at);
      if (pressedAt.size > 256) pressedAt.delete(pressedAt.keys().next().value);
      current?.send(msg);
      win.presses++;
      setTimeout(press, setup.pressMs * (0.6 + Math.random() * 0.8));
    };
    setTimeout(press, 100);
  }
  function sendBeats() {
    setInterval(() => {
      void post("/beat", { frames: totalFrames, seq: lastFrameSeq, reconnects: recoveries.length, recoveries, dropWhy, forced, heap: performance.memory?.usedJSHeapSize || 0, hidden: document.hidden }).catch(() => {
      });
    }, 250);
  }
  function report(w, stats) {
    const m = w.meter;
    return {
      label: setup.label,
      kind: setup.kind,
      seconds: setup.seconds,
      ua: navigator.userAgent,
      frames: Object.fromEntries(Object.entries(m.frames).map(([k, s]) => [k, summary(s)])),
      presses: Object.fromEntries(Object.entries(m.presses).map(([k, s]) => [k, summary(s)])),
      glass: summary(w.glass),
      photon: summary(w.photon),
      madeToHanded: summary(w.handed),
      interval: summary(w.gaps),
      pixels: { read: w.read, bad: w.bad, skipped: w.skipped, out: w.out, pressCount: w.presses, dark: w.dark, darkRuns: w.darkRuns },
      misfiled: w.misfiled,
      stats,
      waitTrace: w.waitTrace,
      shifted: current?.lock?.shifted,
      recoveries,
      dropWhy,
      forced,
      heap: performance.memory?.usedJSHeapSize || 0
    };
  }
  function nextWindow() {
    const old = win;
    const fresh = new Window();
    fresh.meter = old.meter;
    for (const s of [...Object.values(old.meter.frames), ...Object.values(old.meter.presses)]) s.clear();
    win = fresh;
    return old;
  }
  async function main() {
    say("connecting");
    try {
      await connect(true);
    } catch (e) {
      await post("/results", { error: String(e?.message || e) });
      return;
    }
    sendBeats();
    if (setup.reconnectEvery > 0) {
      setInterval(() => {
        if (!reconnecting) {
          forced++;
          void reconnect();
        }
      }, setup.reconnectEvery * 1e3);
    }
    await sleep(3e3);
    nextWindow();
    startPressing();
    say("measuring");
    if (setup.every > 0) {
      for (; ; ) {
        await sleep(setup.every * 1e3);
        settle();
        const stats2 = await chromeStats(current);
        await post("/partial", report(win, stats2));
        nextWindow();
      }
    }
    await sleep(setup.seconds * 1e3);
    await sleep(200);
    settle();
    const stats = await chromeStats(current);
    await post("/shot", await picture());
    await post("/results", { ...report(win, stats), colours: current && reader.colours(current.element, current.element.videoWidth || current.element.width, current.element.videoHeight || current.element.height) });
    say("done");
  }
  async function picture() {
    const v = current?.element;
    const w = v?.videoWidth || v?.width, h = v?.videoHeight || v?.height;
    if (!w) return { png: "" };
    const c = document.createElement("canvas");
    c.width = w;
    c.height = h;
    c.getContext("2d").drawImage(v, 0, 0);
    return { png: c.toDataURL("image/png"), seq: reader.read(v, w, h)?.seq };
  }
  async function chromeStats(t) {
    const pc = t?.pc;
    if (!pc) return {};
    const out = {};
    const report2 = await pc.getStats();
    report2.forEach((s) => {
      if (s.type === "inbound-rtp" && s.kind === "video") {
        out.decoder = s.decoderImplementation;
        out.powerEfficient = s.powerEfficientDecoder;
        out.frames = s.framesDecoded;
        out.dropped = s.framesDropped;
        out.lost = s.packetsLost;
        out.nacks = s.nackCount;
        out.plis = s.pliCount;
        out.jitterBufferMs = s.jitterBufferEmittedCount ? round(s.jitterBufferDelay / s.jitterBufferEmittedCount * 1e3) : null;
        out.jitterTargetMs = s.jitterBufferEmittedCount ? round(s.jitterBufferTargetDelay / s.jitterBufferEmittedCount * 1e3) : null;
        out.decodeMs = s.framesDecoded ? round(s.totalDecodeTime / s.framesDecoded * 1e3) : null;
        out.interFrameMs = s.framesDecoded ? round(s.totalInterFrameDelay / s.framesDecoded * 1e3) : null;
        out.kbps = s.bytesReceived;
      }
      if (s.type === "inbound-rtp" && s.kind === "audio") {
        out.audioBufferMs = s.jitterBufferEmittedCount ? round(s.jitterBufferDelay / s.jitterBufferEmittedCount * 1e3) : null;
        out.audioConcealed = s.concealedSamples;
        out.audioSamples = s.totalSamplesReceived;
        out.audioFaster = s.removedSamplesForAcceleration;
        out.audioSlower = s.insertedSamplesForDeceleration;
      }
      if (s.type === "candidate-pair" && s.nominated && s.currentRoundTripTime != null) out.rttMs = round(s.currentRoundTripTime * 1e3);
    });
    return out;
  }
  main().catch((e) => {
    void post("/results", { error: String(e) });
  });
})();
