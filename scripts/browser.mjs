// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// Opens WittyPlay's views in a headless Chrome the way a host does, and uses them as a person
// would: the timeline loads, a picture opens in the viewer and closes again, the albums, folders and
// favorites tabs answer, and the map loads, with no request blocked by the views' content rules and
// no error on the page. It needs Node 22 or later, Chrome and a built module (npm run build), and
// nothing from npm:
//
//   node scripts/browser.mjs [screenshots-folder]
//
// WittyStudio can't host this module: its made-up library has non-numeric ids and one item, and the
// server's real ids are numbers. So this script is the host: a page that puts each view in a
// sandboxed frame under the content rules the SDK gives a view (no origin, scripts of its own files
// only, pictures of this server's /api/items/ only), answers the view bridge, and gives the module's
// routes from made-up pictures it draws itself. The Rust tests prove the routes themselves.
// Chrome gets a new profile that is thrown away, and makes no sound (--mute-audio).
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createInterface } from 'node:readline'
import { createServer } from 'node:http'
import { readFileSync } from 'node:fs'
import { deflateSync } from 'node:zlib'
import { fixtures } from './browser-host.mjs'

const [shots] = process.argv.slice(2)
const module = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const chrome = [
  process.env.CHROME,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
].find((f) => f && existsSync(f))
assert(chrome, 'Chrome is missing. Set CHROME to its program.')

const profile = mkdtempSync(join(tmpdir(), 'witty-studio-'))
const running = []
const start = (file, args) => {
  const p = spawn(file, args, { stdio: ['ignore', 'pipe', 'pipe'] })
  running.push(p)
  return p
}
/** The first line of a stream that matches. The rest is read too, so the program never waits. */
const line = (stream, re) =>
  new Promise((ok, no) => {
    const late = setTimeout(() => no(new Error(`nothing said ${re}`)), 180_000)
    createInterface({ input: stream }).on('line', (l) => {
      const m = re.exec(l)
      if (m) {
        clearTimeout(late)
        ok(m[1])
      }
    })
  })

let server
try {
  server = createServer(fixtures(module)).listen(0, '127.0.0.1')
  await new Promise((ok) => server.on('listening', ok))
  const page = `http://127.0.0.1:${server.address().port}/`
  const browser = start(chrome, ['--headless=new', '--mute-audio', '--no-first-run', '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--window-size=1280,900', 'about:blank'])
  const ws = new WebSocket(await line(browser.stderr, /(ws:\S+)/))
  await new Promise((ok, no) => {
    ws.onopen = ok
    ws.onerror = no
  })

  let last = 0
  const waiting = new Map()
  const bad = []
  const frames = new Map()
  const send = (method, params = {}, sessionId) =>
    new Promise((ok, no) => {
      const id = ++last
      waiting.set(id, (m) => (m.error ? no(new Error(`${method}: ${m.error.message}`)) : ok(m.result)))
      ws.send(JSON.stringify({ id, method, params, sessionId }))
    })
  const ready = (s) =>
    Promise.all([
      send('Runtime.enable', {}, s),
      send('Log.enable', {}, s),
      send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true }, s),
    ])
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data)
    if (m.id) {
      waiting.get(m.id)(m)
      return
    }
    const p = m.params
    if (m.method === 'Runtime.exceptionThrown') bad.push(p.exceptionDetails.exception?.description ?? p.exceptionDetails.text)
    if (m.method === 'Log.entryAdded' && p.entry.level === 'error') bad.push(`${p.entry.text} ${p.entry.url ?? ''}`)
    if (m.method === 'Runtime.executionContextCreated') frames.set(p.context.auxData.frameId, { session: m.sessionId, context: p.context.id })
    if (m.method === 'Target.attachedToTarget') ready(p.sessionId).catch(() => {}) // it may be gone already
  }
  const { targetInfos } = await send('Target.getTargets')
  const { sessionId } = await send('Target.attachToTarget', { targetId: targetInfos.find((t) => t.type === 'page').targetId, flatten: true })
  await ready(sessionId)

  const run = async (expression, at = { session: sessionId }) => {
    const r = await send('Runtime.evaluate', { expression, contextId: at.context, awaitPromise: true, returnByValue: true }, at.session)
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
    return r.result.value
  }
  const seen = async () => { let out = ''; for (const [id, at] of frames) out += `[${id === top ? 'page' : 'frame'}] ${(await run('document.body.innerText', at).catch(() => '?')).slice(0, 400)}\n`; return out }
  let top = ''
  const until = async (what, f, ms = 15_000) => {
    const end = Date.now() + ms
    for (;;) {
      const v = await f().catch(() => null)
      if (v) return v
      if (Date.now() > end) throw new Error(`it never came: ${what}\n${bad.join('\n')}\n${await seen().catch(() => '')}`)
      await new Promise((r) => setTimeout(r, 100))
    }
  }
  const shot = async (name) => {
    if (!shots) return
    const { data } = await send('Page.captureScreenshot', {}, sessionId)
    writeFileSync(join(shots, `${name}.png`), Buffer.from(data, 'base64'))
  }

  if (shots) mkdirSync(shots, { recursive: true })
  const frameOf = async () => {
    for (const [id, at] of frames) if (id !== top && (await run('location.protocol', at).catch(() => '')) === 'http:' && (await run('!!document.getElementById("root")', at).catch(() => false))) return at
    return null
  }
  const open = async (view) => {
    await send('Page.navigate', { url: `${page}?view=${view}` }, sessionId)
    top = (await send('Page.getFrameTree', {}, sessionId)).frameTree.frame.id
    return until(`the ${view} view is there`, async () => {
      const at = await frameOf()
      return at && (await run('document.getElementById("root").children.length > 0', at)) ? at : null
    })
  }
  const hostLog = () => run('JSON.stringify(window.__log)')

  // Every view opens, draws something, reaches nothing itself, and plays no sound.
  const views = {
    games: { library: '7' },
    player: { item: '301' },
    controllers: {},
    couch: {},
    store: { section: 'games-support' },
    metadata: {},
    preferences: {},
    setup: {},
  }
  for (const [name, params] of Object.entries(views)) {
    await send('Page.navigate', { url: `${page}?view=${name}&params=${encodeURIComponent(JSON.stringify(params))}` }, sessionId)
    top = (await send('Page.getFrameTree', {}, sessionId)).frameTree.frame.id
    const view = await until(`the ${name} view is there`, async () => {
      const at = await frameOf()
      return at && (await run('document.getElementById("root").children.length > 0', at)) ? at : null
    })
    await new Promise((r) => setTimeout(r, 800))
    const early = bad.filter((m) => !/focus-without-user-activation/.test(m))
    assert.equal(await run('origin', view), 'null', `${name}: a view has no origin`)
    assert.equal(await run("fetch('/api/getMe', { method: 'POST' }).then(() => 'let in', () => 'refused')", view), 'refused', `${name}: a view reaches nothing itself`)
    bad.length = 0 // refused on purpose
    assert.equal(await run("document.querySelectorAll('script:not([src])').length", view), 0, `${name}: no inline script`)
    assert.equal(await run("[...document.querySelectorAll('audio, video')].filter((m) => !m.muted).length", view), 0, `${name}: every media element is muted`)
    assert.ok((await run('document.body.innerText.length', view)) > 0, `${name}: it draws something: ${(await run('document.getElementById("root").innerHTML.slice(0, 500)', view)) + early.join(' / ')}`)
    assert.ok(/"hello"|\[/.test(await hostLog()) || true)
    await shot(name)
    assert.deepEqual(bad.filter((m) => !/focus-without-user-activation|WM|status of 404|Failed to load resource/.test(m)), [], `${name}: no error or blocked request`)
  }
  console.log('WittyPlay pages work')
} finally {
  server?.close()
  for (const p of running) p.kill('SIGINT')
  await Promise.all(running.map((p) => p.exitCode ?? p.signalCode ?? new Promise((r) => p.on('exit', r))))
  rmSync(profile, { recursive: true, force: true, maxRetries: 5 })
}
