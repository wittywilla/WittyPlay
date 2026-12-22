// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The parts of noVNC that desktop.ts uses. noVNC has no types of its own. What begins with an underscore isn't in its
// documented interface, which is why package.json names one exact version.
declare module '@novnc/novnc' {
  /** noVNC's queues over the socket. */
  export interface Queue {
    rQpeek8(): number
    rQshift8(): number
    rQshift32(): number
    rQskipBytes(n: number): void
    /** True when fewer than `n` bytes are here; what was read is then given back by `goback`. */
    rQwait(what: string, n: number, goback?: number): boolean
    sQpush8(n: number): void
    sQpush16(n: number): void
    flush(): void
  }
  export default class RFB extends EventTarget {
    static messages: { pointerEvent(s: Queue, x: number, y: number, mask: number): void }
    constructor(target: Element, channel: WebSocket, options?: { shared?: boolean })
    scaleViewport: boolean
    background: string
    focus(options?: FocusOptions): void
    disconnect(): void
    sendKey(keysym: number, code: string | null, down?: boolean): void
    protected _sock: Queue
    protected _FBU: { rects: number }
    protected _keyboard: { _allKeysUp(): void }
    _normalMsg(): boolean
  }
}
