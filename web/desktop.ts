// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A standalone emulator's own desktop, drawn by noVNC over a socket of the module's. The desktop is KasmVNC's, which
// speaks RFB with two differences of its own: a longer pointer message, and messages noVNC doesn't know. Text on the
// socket is never the desktop's: it's the module saying that the game has ended or that the desktop didn't answer.
import RFB, { type Queue } from '@novnc/novnc'

// KasmVNC's pointer message: 16 bits of buttons, the place, and how far a wheel turned each way (SMsgReader.cxx,
// readPointerEvent). A wheel is sent as noVNC does, by its buttons, which KasmVNC takes too.
export function pointerEvent(s: Queue, x: number, y: number, mask: number) {
  s.sQpush8(5)
  s.sQpush16(mask & 0x7fff)
  s.sQpush16(x)
  s.sQpush16(y)
  s.sQpush16(0)
  s.sQpush16(0)
  s.flush()
}
RFB.messages.pointerEvent = pointerEvent

// Steps over a message made of a type and one length-prefixed text. False when not all of it is here yet, with
// nothing taken.
function text(s: Queue): boolean {
  s.rQskipBytes(1)
  if (s.rQwait('length', 4, 1)) return false
  const n = s.rQshift32()
  if (s.rQwait('text', n, 5)) return false
  s.rQskipBytes(n)
  return true
}

// The desktop's clipboard, of any number of kinds. A game's desktop doesn't reach the person's clipboard.
function clipboard(s: Queue): boolean {
  let at = 2
  s.rQskipBytes(1)
  if (s.rQwait('kinds', 1, 1)) return false
  for (let kinds = s.rQshift8(); kinds > 0; kinds--) {
    if (s.rQwait('kind length', 1, at)) return false
    const kind = s.rQshift8()
    if (s.rQwait('kind', kind + 4, at + 1)) return false
    s.rQskipBytes(kind)
    const n = s.rQshift32()
    at += 1 + kind + 4
    if (s.rQwait('contents', n, at)) return false
    s.rQskipBytes(n)
    at += n
  }
  return true
}

const nothing = (s: Queue): boolean => { s.rQskipBytes(1); return true }

/** What KasmVNC says on its own that isn't in RFB (common/rfb/msgTypes.h), by the message's type. */
export const OWN: Record<number, (s: Queue) => boolean> = {
  179: nothing, // asks how fast pictures are drawn
  180: clipboard,
  187: nothing, // an administrator's wish for a captured pointer
  253: text, // someone connected
  254: text, // someone left
}

class Rfb extends RFB {
  _normalMsg(): boolean {
    const own = this._FBU.rects > 0 ? undefined : OWN[this._sock.rQpeek8()]
    return own ? own(this._sock) : super._normalMsg()
  }

  letGo() { this._keyboard._allKeysUp() }
}

/** What a connection ended with: `code` is `no-session` when the game is over. */
export type Gone = Error & { code: string }
const gone = (code: string, message: string): Gone => Object.assign(new Error(message), { code })

// X's names for the keys an on-screen keyboard makes that aren't letters.
const BACKSPACE = 0xff08, RETURN = 0xff0d
/** The key a letter is on any keyboard, as X names it. */
export const keyOfLetter = (c: string) => { const p = c.codePointAt(0)!; return p >= 0x20 && p < 0x100 ? p : 0x01000000 | p }

const ANSWER_MS = 15_000

export class Desktop {
  onGone?: (why: Gone) => void
  private over = false
  private constructor(private rfb: Rfb, readonly element: HTMLElement) {}

  /**
   * Shows the desktop at the other end of `ws` in `box`, scaled to it. What the box shows stays until the desktop has
   * connected. It fails with what the module said, and `onGone` hears of a connection that goes later.
   */
  static open(ws: WebSocket, box: HTMLElement, label: string): Promise<Desktop> {
    return new Promise((resolve, reject) => {
      let said: Gone | null = null
      let desktop: Desktop | null = null
      const element = document.createElement('div')
      element.className = 'wp-emu-screen wp-emu-waiting'
      box.append(element)
      // Before noVNC listens, so that it never sees the module's own words.
      ws.addEventListener('message', (e) => {
        if (typeof e.data !== 'string') return
        e.stopImmediatePropagation()
        try {
          const m = JSON.parse(e.data)
          said = gone(String(m.code || m.type), String(m.text || ''))
        } catch { return }
        rfb.disconnect()
      })
      const rfb = new Rfb(element, ws, { shared: true })
      const late = setTimeout(() => { said ??= gone('lost', 'The emulator’s screen didn’t answer.'); rfb.disconnect() }, ANSWER_MS)
      rfb.scaleViewport = true
      rfb.background = '#000'
      const canvas = element.querySelector('canvas')!
      canvas.tabIndex = 0
      canvas.setAttribute('role', 'application')
      canvas.setAttribute('aria-label', label)
      // A key held while the focus goes elsewhere is let go of there, where its release isn't heard.
      canvas.addEventListener('blur', () => rfb.letGo())
      const screen = element.firstElementChild!
      rfb.addEventListener('connect', () => {
        clearTimeout(late)
        element.classList.remove('wp-emu-waiting')
        box.replaceChildren(element)
        desktop = new Desktop(rfb, element)
        resolve(desktop)
      })
      rfb.addEventListener('disconnect', () => {
        clearTimeout(late)
        const why = said ?? gone('lost', '')
        if (!desktop) { element.remove(); reject(why); return }
        // noVNC takes its picture away. The last one stays until there's another to show.
        element.replaceChildren(screen)
        element.inert = true
        desktop.over = true
        desktop.onGone?.(why)
      })
      rfb.addEventListener('securityfailure', () => { said ??= gone('refused', 'The emulator’s screen refused the connection.') })
    })
  }

  focus() { this.rfb.focus({ preventScroll: true }) }

  /** Presses and lets go of the key each letter is on. */
  type(letters: string) { for (const c of letters) this.rfb.sendKey(c === '\n' ? RETURN : keyOfLetter(c), null) }
  erase() { this.rfb.sendKey(BACKSPACE, null) }

  /** Closes it for good; nothing is heard of it after. */
  close() {
    this.onGone = undefined
    if (!this.over) this.rfb.disconnect()
    this.over = true
    this.element.remove()
  }
}
