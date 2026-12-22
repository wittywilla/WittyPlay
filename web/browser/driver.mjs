// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Opens WittyPlay's views in a headless Chrome the way a host does, and uses them as a person would.
// It needs Node 22 or later, Chrome (or Chromium; set CHROME to its program if it is somewhere else)
// and a built module (npm run build), and nothing from npm. Chrome gets a new profile that is thrown
// away, and makes no sound (--mute-audio). Nothing here waits for a set time: everything waits for a
// condition.
//
//   scenario('the consoles page hides what does not play', { view: 'games', params, routes }, async (page) => {
//     await page.click('checkbox', 'Only consoles that play here')
//     await page.gone('Test console B')
//   })
//
// A scenario fails when the page logs an error, has a request blocked by its content rules, calls a
// route the test gave no answer for, or sends or gets what api.json's schemas don't allow.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { after, test } from 'node:test'
import { person, Session, serve } from './host.mjs'
export { person, problem, reply } from './host.mjs'

const chrome = [
  process.env.CHROME,
  '/usr/bin/chromium-browser',
  '/usr/bin/chromium',
  '/usr/bin/google-chrome',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
].find((f) => f && existsSync(f))

const WAIT = 30_000

// What the view shows, after it has drawn twice. A hidden view draws nothing, so it is given a turn of its timers instead.
const SHOWN = 'new Promise((r) => { const done = () => r(document.body.innerHTML.length + " " + performance.getEntriesByType("resource").length); document.hidden ? setTimeout(done) : requestAnimationFrame(() => requestAnimationFrame(done)) })'

/** Waits until `f` answers something true, looking again after each turn of the event loop's timers. */
async function eventually(what, f, ms = WAIT) {
  const end = Date.now() + ms
  let last
  for (;;) {
    try {
      const v = await f()
      if (v) return v
    } catch (e) {
      last = e
    }
    if (Date.now() > end) throw new Error(`it never came: ${typeof what === 'function' ? await what() : what}${last ? `\n${last.message}` : ''}`)
    await new Promise((r) => setTimeout(r, 25))
  }
}

// One Chrome, one profile and one host for each test file (node:test runs files at the same time), ended when the file's tests are done.
let shared = null
after(async () => {
  const b = await shared?.catch(() => null)
  shared = null
  await b?.close()
})
function browser() {
  if (shared) return shared
  shared = (async () => {
    assert(chrome, 'Chrome is missing. Set CHROME to its program.')
    const host = await serve()
    const profile = mkdtempSync(join(tmpdir(), 'witty-browser-'))
    const proc = spawn(chrome, ['--headless=new', '--mute-audio', '--no-first-run', '--no-default-browser-check', '--disable-breakpad', '--disable-crash-reporter', '--disable-background-networking', '--disable-component-update', '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--window-size=1280,900',
      // A person at a desk, with a mouse: a machine with no screen has no pointer, and the views take that for a TV.
      '--blink-settings=primaryPointerType=4,availablePointerTypes=4,primaryHoverType=2,availableHoverTypes=2', 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] })
    const address = await new Promise((ok, no) => {
      const late = setTimeout(() => no(new Error('Chrome said no DevTools address')), 60_000)
      createInterface({ input: proc.stderr }).on('line', (l) => {
        const m = /(ws:\S+)/.exec(l)
        if (m) { clearTimeout(late); ok(m[1]) }
      })
      proc.on('error', no)
      proc.on('exit', (c) => no(new Error(`Chrome ended (${c})`)))
    })
    const ws = new WebSocket(address)
    await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no })
    let last = 0
    const waiting = new Map()
    const listeners = new Set()
    const send = (method, params = {}, sessionId) =>
      new Promise((ok, no) => {
        const id = ++last
        waiting.set(id, (m) => (m.error ? no(new Error(`${method}: ${m.error.message}`)) : ok(m.result)))
        ws.send(JSON.stringify({ id, method, params, sessionId }))
      })
    ws.onmessage = ({ data }) => {
      const m = JSON.parse(data)
      if (m.id) { waiting.get(m.id)?.(m); waiting.delete(m.id) } else for (const f of listeners) f(m)
    }
    const close = async () => {
      host.close()
      ws.close()
      // Ended by a signal leaves exitCode null: its 'exit' has been and gone, and waiting for another never ends.
      if (proc.exitCode === null && proc.signalCode === null) {
        const ended = new Promise((r) => proc.on('exit', r))
        proc.kill('SIGINT')
        await ended
      }
      // A helper Chrome started may still hold the pipe its messages came over, which would keep this file's tests from ending.
      proc.stderr.destroy()
      rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
    }
    return { host, send, listeners, close }
  })()
  // A Chrome that did not come up is tried again by the next test.
  shared.catch(() => { shared = null })
  return shared
}

const KEYS = {
  Enter: ['Enter', 13, '\r'], Escape: ['Escape', 27], Tab: ['Tab', 9], ' ': ['Space', 32, ' '], Backspace: ['Backspace', 8],
  ArrowLeft: ['ArrowLeft', 37], ArrowUp: ['ArrowUp', 38], ArrowRight: ['ArrowRight', 39], ArrowDown: ['ArrowDown', 40], Home: ['Home', 36], End: ['End', 35],
  F1: ['F1', 112], F2: ['F2', 113], F3: ['F3', 114], F4: ['F4', 115], F5: ['F5', 116], F6: ['F6', 117], F7: ['F7', 118], F8: ['F8', 119], F9: ['F9', 120], F10: ['F10', 121], F11: ['F11', 122], F12: ['F12', 123],
}

const matches = (name, want) => (want === undefined ? true : want instanceof RegExp ? want.test(name) : name === want)

/** A view that is open, as the person and the host see it. */
export class Page {
  constructor(b, tab, session) {
    this.b = b
    this.tab = tab
    this.session = session
    this.frame = null
  }

  get calls() { return this.session.calls }
  get asked() { return this.session.asked }
  get saved() { return this.session.saved }
  /** Waits for the host to have saved a file for the person (the `nth`). */
  savedFile(nth = 0) { return this.until('a file to be saved', () => this.saved[nth]) }
  /** What the host keeps for the person under this key (witty.storage). */
  kept(key) { return this.session.person.storage.get(key) }

  /** Runs an expression in the view and gives its value. */
  async eval(expression) {
    const r = await this.b.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: true }, this.frame)
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
    return r.result.value
  }

  /** The words on the page. */
  text() { return this.eval('document.body.innerText') }

  /** Waits until the condition answers something true, and gives it. */
  until(what, f, ms) { return eventually(async () => `${what}\n${await this.report()}`, f, ms) }

  async report() {
    const text = await this.text().catch(() => '?')
    return `calls: ${this.calls.map((c) => c.op).join(', ')}\nerrors: ${this.session.errors.join('\n')}\npage: ${text.slice(0, 1500)}`
  }

  /** Waits for words (a string or a pattern) to be on the page. */
  async see(want) {
    await this.until(`to see ${want}`, async () => (want instanceof RegExp ? want.test(await this.text()) : (await this.text()).includes(want)))
  }

  /** Waits for words to have left the page. */
  async gone(want) {
    await this.until(`${want} to go`, async () => !(want instanceof RegExp ? want.test(await this.text()) : (await this.text()).includes(want)))
  }

  /** The elements with a role (and name) as a screen reader has them, in the page's order. */
  async all(role, name, { within } = {}) {
    const { nodes } = await this.b.send('Accessibility.getFullAXTree', {}, this.frame)
    const byId = new Map(nodes.map((n) => [n.nodeId, n]))
    let pool = nodes
    if (within) {
      const [scopeRole, scopeName] = within
      const scope = nodes.find((n) => !n.ignored && n.role?.value === scopeRole && matches(n.name?.value ?? '', scopeName))
      if (!scope) return []
      pool = []
      const walk = (n) => { pool.push(n); for (const c of n.childIds ?? []) if (byId.has(c)) walk(byId.get(c)) }
      walk(scope)
    }
    return pool
      .filter((n) => !n.ignored && n.role?.value === role && matches(n.name?.value ?? '', name) && n.backendDOMNodeId)
      .map((n) => ({
        id: n.backendDOMNodeId,
        name: n.name?.value ?? '',
        value: n.value?.value,
        description: n.description?.value,
        ...Object.fromEntries((n.properties ?? []).map((p) => [p.name, p.value.value === 'true' ? true : p.value.value === 'false' ? false : p.value.value])),
      }))
  }

  /** The first element with a role and name, once there is one. */
  find(role, name, o = {}) {
    return this.until(`a ${role} named ${name}`, async () => (await this.all(role, name, o))[o.nth ?? 0])
  }

  /** Waits until no element has this role and name. */
  none(role, name, o) {
    return this.until(`no ${role} named ${name}`, async () => (await this.all(role, name, o)).length === 0)
  }

  async object(id) {
    return (await this.b.send('DOM.resolveNode', { backendNodeId: id }, this.frame)).object.objectId
  }

  async on(id, fn, ...args) {
    const r = await this.b.send('Runtime.callFunctionOn', { objectId: await this.object(id), functionDeclaration: fn, arguments: args.map((value) => ({ value })), returnByValue: true, awaitPromise: true, userGesture: true }, this.frame)
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
    return r.result.value
  }

  // Where to press an element: its middle, once it is there and nothing covers it. A box or radio button that
  // is drawn by its label is pressed on the label.
  async point(id) {
    return this.on(id, `function () {
      let el = this.nodeType === 1 ? this : this.parentElement
      const at = (e, r) => { if (!r.width || !r.height) return null; const x = r.x + r.width / 2, y = r.y + r.height / 2; const hit = document.elementFromPoint(x, y); return hit && (e === hit || e.contains(hit) || hit.closest('label') === e) ? { x, y } : null }
      // A link that goes on over the end of a line has a box on each, and the middle of them all may be beside it.
      const seen = (e) => at(e, e.getBoundingClientRect()) || [...e.getClientRects()].map((r) => at(e, r)).find(Boolean) || null
      const find = () => seen(el) || [...(el.labels || []), el.closest('label')].filter(Boolean).map(seen).find(Boolean) || null
      // Scrolled only when it can't be pressed where it is, as a person does: a scroll closes an open menu.
      return find() || (el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' }), find())
    }`)
  }

  /**
   * Waits for the view to have had its answers and drawn them, as a person does who does not press on a page that is still
   * moving. An answer a test holds back for good is waited for only a little while.
   */
  async calm() {
    const end = Date.now() + 2000
    await this.until('the answers to arrive', () => this.session.pending === 0 || Date.now() > end)
    await this.eval(SHOWN)
  }

  /** Presses the mouse, as a person does, on the element `find` gives, once it stands still and nothing covers it. */
  async press_(find, what) {
    await this.calm()
    const { x, y } = await this.until(`${what} to be where it can be pressed`, async () => {
      const el = await find()
      if (!el) return null
      const before = await this.point(el.id)
      await this.eval(SHOWN)
      const now = await this.point(el.id)
      return before && now && before.x === now.x && before.y === now.y ? now : null
    })
    for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
      await this.b.send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 }, this.frame)
    }
  }

  /** Clicks the element with this role and name, once it is there and enabled. */
  async click(role, name, o = {}) {
    await this.press_(async () => {
      const e = (await this.all(role, name, o))[o.nth ?? 0]
      return e && !e.disabled ? e : null
    }, `an enabled ${role} named ${name}`)
  }

  /** Types a key: 'Enter', 'Escape', 'F8', 'a', with `{ ctrl, shift, alt }`. */
  async press(key, { ctrl, shift, alt } = {}) {
    const [code, vk, text] = KEYS[key] ?? [/\d/.test(key) ? `Digit${key}` : `Key${key.toUpperCase()}`, key.toUpperCase().charCodeAt(0), key]
    const modifiers = (alt ? 1 : 0) | (ctrl ? 2 : 0) | (shift ? 8 : 0)
    const base = { key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk, modifiers }
    await this.b.send('Input.dispatchKeyEvent', { type: text && !ctrl && !alt ? 'keyDown' : 'rawKeyDown', ...base, ...(text && !ctrl && !alt ? { text } : {}) }, this.frame)
    await this.b.send('Input.dispatchKeyEvent', { type: 'keyUp', ...base }, this.frame)
  }

  /** Clicks into a field and types over what it holds. */
  async type(role, name, value, o) {
    await this.press_(async () => (await this.all(role, name, o))[o?.nth ?? 0], `${role} ${name}`)
    const el = await this.find(role, name, o)
    await this.on(el.id, 'function () { this.focus(); this.select && this.select() }')
    if (value === '') await this.press('Backspace')
    else await this.b.send('Input.insertText', { text: value }, this.frame)
  }

  /** Picks an option of a list by the words it shows. */
  async choose(name, option, o) {
    const el = await this.find('combobox', name, o)
    await this.until(`the option ${option} of ${name}`, () => this.on(el.id, `function (want) {
      const found = [...this.options].find((x) => x.label.trim() === want || x.text.trim() === want)
      if (!found) return false
      Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(this, found.value)
      this.dispatchEvent(new Event('input', { bubbles: true }))
      this.dispatchEvent(new Event('change', { bubbles: true }))
      return true
    }`, option))
  }

  /** Puts a file into a file field, as choosing it in the person's file dialog does. */
  async chooseFile(selector, name, contents, type = 'application/octet-stream') {
    await this.until(`a file field ${selector}`, () => this.eval(`(() => {
      const input = document.querySelector(${JSON.stringify(selector)})
      if (!input) return false
      const files = new DataTransfer()
      files.items.add(new File([${JSON.stringify(contents)}], ${JSON.stringify(name)}, { type: ${JSON.stringify(type)} }))
      input.files = files.files
      input.dispatchEvent(new Event('change', { bubbles: true }))
      return true
    })()`))
  }

  /** Waits for the route to have been called (the `nth` time), and gives the call. */
  called(op, { nth = 0, where } = {}) {
    return this.until(`a call of ${op}`, () => this.calls.filter((c) => c.op === op && (!where || where(c)))[nth])
  }

  /** Waits for the view to have asked the host for this (navigate, close, notify, play, save). */
  askedFor(method, { nth = 0 } = {}) {
    return this.until(`the host asked to ${method}`, () => this.asked.filter((a) => a.method === method)[nth]).then((a) => a.params)
  }

  /** Waits until the view has stopped asking and drawing, before a test says something did not happen. */
  async settled() {
    let was = ''
    let same = 0
    await this.until('the page to settle', async () => {
      const now = `${this.calls.length} ${this.asked.length} ${this.session.pending} ${await this.eval(SHOWN)}`
      same = now === was && this.session.pending === 0 ? same + 1 : 0
      was = now
      return same >= 8
    })
  }

  /** Puts another tab in front, so the view is hidden as when a person changes tabs; `show` comes back. */
  async hide() {
    const { targetId } = await this.b.send('Target.createTarget', { url: 'about:blank' })
    this.other = targetId
    await this.b.send('Target.activateTarget', { targetId })
    await this.until('the view to be hidden', () => this.eval('document.hidden'))
  }

  async show() {
    await this.b.send('Target.activateTarget', { targetId: this.tab })
    await this.b.send('Target.closeTarget', { targetId: this.other })
    await this.until('the view to be seen', () => this.eval('!document.hidden'))
  }

  /** Tells the view something, as the host does (theme.changed, visibility, back, message). */
  async emit(method, params) {
    await this.b.send('Runtime.evaluate', { expression: `window.__emit(${JSON.stringify(method)}, ${JSON.stringify(params)})` }, this.top)
  }

  /** A picture of the page, into the folder SHOTS names. */
  async shot(name) {
    if (!process.env.SHOTS) return
    mkdirSync(process.env.SHOTS, { recursive: true })
    const { data } = await this.b.send('Page.captureScreenshot', {}, this.top)
    writeFileSync(join(process.env.SHOTS, `${name}.png`), Buffer.from(data, 'base64'))
  }
}

/** Fails when the view broke a rule. */
export function clean(page) {
  assert.deepEqual(page.session.errors, [], 'no console error, blocked request, unanswered route or answer off its schema')
}

/**
 * Opens a view. `options`: view, params, routes ({ operationId: answer | ({ path, query, body, n }) => answer }),
 * sockets ({ operationId: (socket, { path, query }) => {} }), admin, device, platform, bridge ({ navigate: (params) => ... }),
 * init (a script run in the view before its own), person (whose storage it is, to open another view as them), else choices
 * (what they chose before) and firstLaunch (the first-time tip opens).
 */
export async function open({ init, firstLaunch, choices, admin = true, person: who, ...options }) {
  options.person = who ?? person({ admin, choices, firstLaunch })
  const b = await browser()
  const session = new Session(options)
  b.host.use(session)
  const { targetId } = await b.send('Target.createTarget', { url: 'about:blank' })
  const { sessionId: top } = await b.send('Target.attachToTarget', { targetId, flatten: true })
  const page = new Page(b, targetId, session)
  page.top = top
  const mine = new Set([top])
  const listen = (m) => {
    if (!mine.has(m.sessionId)) return
    const p = m.params
    if (m.method === 'Runtime.exceptionThrown') session.errors.push(p.exceptionDetails.exception?.description ?? p.exceptionDetails.text)
    if (m.method === 'Runtime.consoleAPICalled' && (p.type === 'error' || p.type === 'assert')) session.errors.push(p.args.map((a) => a.value ?? a.description).join(' '))
    // A frame that moves the focus before the person has pressed anything in it (a remote starts on a button) is noted by
    // Chrome as an error; it refuses nothing of the view's content rules, and hosts do not turn it off.
    if (m.method === 'Log.entryAdded' && p.entry.level === 'error' && !p.entry.text.includes('focus-without-user-activation')) session.errors.push(`${p.entry.text} ${p.entry.url ?? ''}`)
    if (m.method === 'Target.attachedToTarget') {
      const s = p.sessionId
      mine.add(s)
      // The view's frame waits until it is watched, so nothing it does is missed.
      ;(async () => {
        await Promise.all([b.send('Runtime.enable', {}, s), b.send('Log.enable', {}, s), b.send('Page.enable', {}, s), b.send('DOM.enable', {}, s)])
        if (init) await b.send('Page.addScriptToEvaluateOnNewDocument', { source: init, runImmediately: true }, s)
        if (p.targetInfo.type === 'iframe') page.frame = s
        await b.send('Runtime.runIfWaitingForDebugger', {}, s)
      })().catch((e) => session.errors.push(`watching the frame: ${e.message}`))
    }
  }
  b.listeners.add(listen)
  page.done = async () => {
    b.listeners.delete(listen)
    if (page.other) await b.send('Target.closeTarget', { targetId: page.other }).catch(() => {})
    await b.send('Target.closeTarget', { targetId })
    b.host.drop()
    b.host.use(null)
  }
  try {
    await Promise.all([b.send('Runtime.enable', {}, top), b.send('Log.enable', {}, top), b.send('Page.enable', {}, top)])
    await b.send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true }, top)
    await b.send('Target.activateTarget', { targetId })
    await b.send('Page.navigate', { url: `${b.host.origin}/?view=${options.view}&page=${session.page}` }, top)
    await eventually(async () => `the ${options.view} view is there\n${await page.report()}`, () => page.frame && page.eval('document.getElementById("root").children.length > 0'))
  } catch (e) {
    await page.done()
    throw e
  }
  return page
}

/** A test that opens a view, uses it, and then checks that no rule was broken. */
export function scenario(name, options, body) {
  test(name, { timeout: 90_000 }, async () => {
    const page = await open(typeof options === 'function' ? options() : options)
    try {
      await body(page)
      await page.settled()
      clean(page)
    } catch (e) {
      await page.shot(name.replace(/\W+/g, '-')).catch(() => {})
      if (page.session.errors.length) e.message += `\nThe page also: ${page.session.errors.join('\n')}`
      throw e
    } finally {
      await page.done()
    }
  })
}
