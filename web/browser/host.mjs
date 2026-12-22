// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The made-up host: a page that holds a view in a sandboxed frame and answers the view bridge, the
// built views under the content rules a host gives a view, the module's routes (from the test's
// fixtures, checked against api.json) and its sockets.
import { createHash } from 'node:crypto'
import { EventEmitter } from 'node:events'
import { existsSync, readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { extname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { png } from './png.mjs'
import { answerProblems, known, requestProblems } from './schema.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css' }

const HOST_PAGE = `<!doctype html><meta charset="utf-8"><title>host</title>
<style>html,body,iframe{margin:0;width:100%;height:100%;border:0;overflow:hidden}</style>
<iframe id="v" sandbox="allow-scripts" allow="fullscreen; gamepad; autoplay"></iframe>
<script src="/host.js"></script>`

// Runs in the host page. Every request of the view goes to this server.
const HOST_JS = `
const q = new URLSearchParams(location.search)
const view = q.get('view')
const frame = document.getElementById('v')
const post = async (path, body) => (await fetch(path, { method: 'POST', body: JSON.stringify(body) })).json()
const plain = async (body) => body instanceof Blob ? { file: { type: body.type, size: body.size, text: body.size < 65536 ? await body.text() : '' } } : body
frame.addEventListener('load', () => {
  const { port1, port2 } = new MessageChannel()
  window.__emit = (method, params) => port1.postMessage({ jsonrpc: '2.0', method, params })
  port1.onmessage = async ({ data: m }) => {
    if (!m.method || m.id === undefined) return
    let params = m.params
    if (m.method === 'call' && params.body !== undefined) params = { ...params, body: await plain(params.body) }
    const r = await post('/bridge/' + m.method + '?page=' + q.get('page'), params || {})
    port1.postMessage(r.error ? { jsonrpc: '2.0', id: m.id, error: r.error } : { jsonrpc: '2.0', id: m.id, result: r.result })
  }
  frame.contentWindow.postMessage({ witty: 7 }, '*', [port2])
})
frame.src = '/view/' + view + '/index.html'
`

/** An answer with a status: \`reply(409, problem)\`. */
export class Reply {
  constructor(status, body) {
    this.status = status
    this.body = body
  }
}
export const reply = (status, body) => new Reply(status, body)
/** A failure as the module says one. */
export const problem = (status, code, title, detail = title) => reply(status, { title, status, code, detail })

/** One open view: what it asked of the host, and what the test answers it with. */
export class Session {
  constructor({ view, params = {}, routes = {}, sockets = {}, admin = true, platform = 'web', hello = {}, bridge = {} }) {
    Object.assign(this, { view, routes, sockets, bridge })
    this.hello = { api: 7, module: 'wittyplay', view, params, person: { name: 'Alex', admin }, platform, theme: { mode: 'dark', tokens: {} }, locale: 'en', ...hello }
    /** The routes called, in order: { op, path, query, body }. */
    this.calls = []
    /** What else the view asked of the host: { method, params } (navigate, play, notify, close, save, socket, resize, image). */
    this.asked = []
    /** What broke a rule: a console error, a blocked request, a fixture off its schema, a route with no fixture. */
    this.errors = []
    this.pending = 0
  }

  async answer(method, params) {
    if (method === 'hello') return { result: this.hello }
    if (method === 'call') return this.call(params)
    this.asked.push({ method, params })
    const own = this.bridge[method]
    if (own) {
      const r = await own(params)
      return r instanceof Reply ? { error: failure(r) } : { result: r ?? {} }
    }
    if (method === 'image') return { result: { url: `${this.origin}/api/items/${params.item}/image?w=${params.width || 0}&kind=${params.kind || 'primary'}` } }
    if (method === 'socket') {
      if (!this.sockets[params.operation]) this.errors.push(`a socket with no fixture: ${params.operation}`)
      return { result: { url: `${this.origin.replace('http', 'ws')}/ws/${params.operation}?path=${encodeURIComponent(JSON.stringify(params.path ?? {}))}&query=${encodeURIComponent(JSON.stringify(params.query ?? {}))}` } }
    }
    if (method === 'save') return { result: { saved: true } }
    return { result: {} }
  }

  async call({ operation: op, path = {}, query = {}, body }) {
    const c = { op, path, query, body }
    this.calls.push(c)
    if (!known(op)) this.errors.push(`${op} is not an operation of api.json`)
    if (!body?.file) for (const p of requestProblems(op, body)) this.errors.push(`${op} was sent a body off its schema: ${p}`)
    if (!(op in this.routes)) {
      this.errors.push(`a route with no fixture: ${op} ${JSON.stringify({ path, query, body })}`)
      return { error: { code: -32000, message: 'no fixture', data: { code: 'failed', status: 500 } } }
    }
    let r = this.routes[op]
    this.pending++
    try {
      if (typeof r === 'function') r = await r({ ...c, n: this.calls.filter((x) => x.op === op).length })
    } finally {
      this.pending--
    }
    const status = r instanceof Reply ? r.status : 200
    const out = r instanceof Reply ? r.body : r
    for (const p of answerProblems(op, status, out)) this.errors.push(`the fixture of ${op} is off its schema: ${p}`)
    return status >= 400 ? { error: failure(r) } : { result: out }
  }
}
const failure = (r) => ({ code: -32000, message: r.body.detail || r.body.title, data: { code: r.body.code, status: r.status } })

// The little of RFC 6455 a test needs: whole frames of text and bytes, both ways.
class Socket extends EventEmitter {
  constructor(stream) {
    super()
    this.stream = stream
    this.received = []
    let have = Buffer.alloc(0)
    stream.on('data', (d) => {
      have = Buffer.concat([have, d])
      for (;;) {
        if (have.length < 2) return
        const op = have[0] & 15
        let len = have[1] & 127
        let at = 2
        if (len === 126) { if (have.length < 4) return; len = have.readUInt16BE(2); at = 4 } else if (len === 127) { if (have.length < 10) return; len = Number(have.readBigUInt64BE(2)); at = 10 }
        const masked = have[1] & 128
        const mask = masked ? have.subarray(at, at + 4) : null
        if (masked) at += 4
        if (have.length < at + len) return
        const data = Buffer.from(have.subarray(at, at + len))
        if (mask) for (let i = 0; i < data.length; i++) data[i] ^= mask[i & 3]
        have = have.subarray(at + len)
        if (op === 8) { this.close(); return }
        if (op === 1 || op === 2) {
          const m = op === 1 ? data.toString() : data
          this.received.push(m)
          this.emit('message', m)
        }
      }
    })
    stream.on('error', () => {})
    stream.on('close', () => this.emit('close'))
  }
  send(message) {
    if (this.stream.destroyed) return
    const text = typeof message === 'string'
    const data = Buffer.from(message)
    const head = data.length < 126 ? Buffer.from([0, data.length]) : data.length < 65536 ? Buffer.from([0, 126, data.length >> 8, data.length & 255]) : (() => { const h = Buffer.alloc(10); h[1] = 127; h.writeBigUInt64BE(BigInt(data.length), 2); return h })()
    head[0] = 0x80 | (text ? 1 : 2)
    this.stream.write(Buffer.concat([head, data]))
  }
  close() { this.stream.destroy() }
}

/** Starts the host. `use(session)` says which test's view it serves now; what an earlier view still asks is not that test's. */
export async function serve() {
  let session = null
  let pages = 0
  const sockets = new Set()
  const pictures = new Map()
  const server = createServer((req, res) => {
    const url = new URL(req.url, 'http://x')
    const origin = `http://${req.headers.host}`
    const send = (code, type, body, extra = {}) => { res.writeHead(code, { 'content-type': type, 'cache-control': 'no-store', ...extra }); res.end(body) }
    if (url.pathname === '/') return send(200, 'text/html', HOST_PAGE)
    if (url.pathname === '/host.js') return send(200, 'text/javascript', HOST_JS)
    if (url.pathname === '/favicon.ico') return send(204, 'text/plain', '')
    if (url.pathname.startsWith('/view/')) {
      const [, , name, ...rest] = url.pathname.split('/')
      const file = join(root, 'web/dist', name, rest.join('/') || 'index.html')
      if (!existsSync(file)) return send(404, 'text/plain', 'no')
      // What a host gives a view: nothing, except its own files, this server's pictures and the sockets it opens for it.
      const csp = `default-src 'none'; script-src 'self' 'wasm-unsafe-eval' ${origin}/view/; style-src 'self' 'unsafe-inline' ${origin}/view/; img-src 'self' ${origin}/api/items/ data: blob:; font-src 'self'; media-src 'self' ${origin}/api/items/ blob:; worker-src blob:; connect-src ${origin.replace('http', 'ws')}/ws/; base-uri 'none'; form-action 'none'`
      return send(200, TYPES[extname(file)] || 'application/octet-stream', readFileSync(file), { 'content-security-policy': csp, 'access-control-allow-origin': '*' })
    }
    const image = /^\/api\/items\/([^/]+)\/image$/.exec(url.pathname)
    if (image) {
      const id = Number(image[1]) || 0
      if (!pictures.has(id)) pictures.set(id, png(48, 64, [40 + (id % 5) * 40, 90, 200 - (id % 4) * 30]))
      // The views read a cover's colour from its picture, so the answer must be readable by a view, which has no origin.
      return send(200, 'image/png', pictures.get(id), { 'access-control-allow-origin': '*' })
    }
    const bridge = /^\/bridge\/(\w+)$/.exec(url.pathname)
    if (!bridge || !session || url.searchParams.get('page') !== String(session.page)) return send(404, 'text/plain', 'no')
    const mine = session
    let body = ''
    req.on('data', (c) => (body += c))
    req.on('end', async () => {
      try {
        send(200, 'application/json', JSON.stringify(await mine.answer(bridge[1], JSON.parse(body))))
      } catch (e) {
        mine.errors.push(`the fixture failed: ${e.stack}`)
        send(200, 'application/json', JSON.stringify({ error: { code: -32000, message: String(e) } }))
      }
    })
  })
  server.on('upgrade', (req, stream) => {
    const url = new URL(req.url, 'http://x')
    const handler = session?.sockets[url.pathname.slice('/ws/'.length)]
    if (!handler) return stream.destroy()
    const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64')
    stream.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`)
    const socket = new Socket(stream)
    sockets.add(socket)
    socket.on('close', () => sockets.delete(socket))
    handler(socket, { path: JSON.parse(url.searchParams.get('path') || '{}'), query: JSON.parse(url.searchParams.get('query') || '{}') })
  })
  await new Promise((ok) => server.listen(0, '127.0.0.1', ok))
  const origin = `http://127.0.0.1:${server.address().port}`
  return {
    origin,
    use(s) { session = s; if (s) Object.assign(s, { origin, page: ++pages }) },
    drop() { for (const s of sockets) s.close() },
    close() { this.drop(); server.closeAllConnections(); server.close() },
  }
}
