// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The made-up host scripts/browser.mjs uses: serves a page that holds a view in a sandboxed frame and
// answers the view bridge, serves the built views under the content rules a host gives a view, and
// gives WittyPlay's routes from made-up answers (no file of anyone's is used).
import { readFileSync, existsSync } from 'node:fs'
import { join, extname } from 'node:path'
import { deflateSync } from 'node:zlib'

const crc = (() => {
  const t = new Uint32Array(256).map((_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0 })
  return (b) => { let c = 0xffffffff; for (const x of b) c = t[(c ^ x) & 255] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0 }
})()
const chunk = (type, data) => {
  const b = Buffer.alloc(12 + data.length)
  b.writeUInt32BE(data.length, 0)
  b.write(type, 4, 'latin1')
  data.copy(b, 8)
  b.writeUInt32BE(crc(b.subarray(4, 8 + data.length)), 8 + data.length)
  return b
}
/** A small PNG of two colours, drawn here. */
export function png(w, h, [r, g, b], [r2, g2, b2]) {
  const raw = Buffer.alloc((w * 3 + 1) * h)
  for (let y = 0; y < h; y++) {
    raw[y * (w * 3 + 1)] = 0
    for (let x = 0; x < w; x++) {
      const o = y * (w * 3 + 1) + 1 + x * 3
      const t = (x + y) % 40 < 20
      raw[o] = t ? r : r2; raw[o + 1] = t ? g : g2; raw[o + 2] = t ? b : b2
    }
  }
  const head = Buffer.alloc(13)
  head.writeUInt32BE(w, 0); head.writeUInt32BE(h, 4); head[8] = 8; head[9] = 2
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', head), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))])
}

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css' }

const HOST_PAGE = `<!doctype html><meta charset="utf-8"><title>host</title>
<style>html,body,iframe{margin:0;width:100%;height:100%;border:0}</style>
<iframe id="v" sandbox="allow-scripts"></iframe>
<script src="/host.js"></script>`

const HOST_JS = `
const view = new URLSearchParams(location.search).get('view')
const params = JSON.parse(new URLSearchParams(location.search).get('params') || '{}')
const frame = document.getElementById('v')
window.__log = []
window.__violations = []
const answers = {
  hello: () => ({ api: 7, module: 'wittyplay', view, params, person: { name: 'Alex', admin: true }, platform: 'web', theme: { mode: 'dark', tokens: {} }, locale: 'en' }),
  call: async (p) => {
    window.__log.push([p.operation])
    const r = await fetch('/api/' + p.operation, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(p) })
    const j = await r.json()
    if (!r.ok) throw { code: -32000, message: j.message || 'failed', data: { code: 'failed', status: r.status } }
    return j
  },
  image: async (p) => {
    if (p.kind !== 'motion') return { url: location.origin + '/api/items/' + p.item + '/image?w=' + (p.width || 0) + '&kind=' + (p.kind || 'primary') }
    // Like the real host: an address for an item with a clip, the problem WM4008 for one without.
    const r = await fetch('/api/clip?item=' + encodeURIComponent(p.item))
    if (!r.ok) throw { code: -32000, message: 'item ' + p.item + ' has no motion clip', data: { code: 'WM4008', status: 404 } }
    return { url: location.origin + (await r.json()).path }
  },
  navigate: (p) => { window.__log.push(['navigate', p]); return {} },
  play: (p) => { window.__log.push(['play', p]); return {} },
  notify: (p) => { window.__log.push(['notify', p]); return {} },
  resize: () => ({}),
  close: () => ({}),
}
frame.addEventListener('load', () => {
  const { port1, port2 } = new MessageChannel()
  window.__port = port1
  port1.onmessage = async ({ data: m }) => {
    if (!m.method || m.id === undefined) return
    try { port1.postMessage({ jsonrpc: '2.0', id: m.id, result: await answers[m.method](m.params) }) }
    catch (e) { port1.postMessage({ jsonrpc: '2.0', id: m.id, error: e && e.message !== undefined ? e : { code: -32000, message: String(e) } }) }
  }
  frame.contentWindow.postMessage({ witty: 7 }, '*', [port2])
})
frame.src = '/view/' + view + '/index.html'
`


const GAMES = Array.from({ length: 6 }, (_, i) => ({ id: 301 + i, title: `Test game ${i + 1}`, console: i % 2 ? 'gb' : 'nes', kind: 'game', poster: 'x', updatedAt: 1, year: 1990 + i }))
const CONSOLES = [{ id: 'nes', name: 'Test console A', short: 'A', ready: true, count: 3, installed: [], standaloneEmulators: [], cores: [], playsOn: '' }, { id: 'gb', name: 'Test console B', short: 'B', ready: true, count: 3, installed: [], standaloneEmulators: [], cores: [], playsOn: '' }]

/** The request handler of the made-up host: a few routes of WittyPlay answered with test data, the rest answered with nothing. */
export function fixtures(module) {
  const pics = new Map()
  return (req, res) => {
    const url = new URL(req.url, 'http://x')
    const send = (code, type, body, extra = {}) => { res.writeHead(code, { 'content-type': type, 'cache-control': 'no-store', ...extra }); res.end(body) }
    const json = (o, code = 200) => send(code, 'application/json', JSON.stringify(o))
    if (url.pathname === '/favicon.ico') return send(204, 'text/plain', '')
    if (url.pathname === '/') return send(200, 'text/html', HOST_PAGE)
    if (url.pathname === '/host.js') return send(200, 'text/javascript', HOST_JS)
    if (url.pathname.startsWith('/view/')) {
      const [, , name, ...rest] = url.pathname.split('/')
      const file = join(module, 'web/dist', name, rest.join('/') || 'index.html')
      if (!existsSync(file)) return send(404, 'text/plain', 'no')
      const origin = `http://${req.headers.host}`
      // What a host gives a view: nothing, except its own files and this server's pictures.
      const csp = `default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' ${origin}/api/items/ data: blob:; font-src 'self'; media-src 'self' ${origin}/api/items/ blob:; worker-src blob:; base-uri 'none'; form-action 'none'`
      return send(200, TYPES[extname(file)] || 'application/octet-stream', readFileSync(file), { 'content-security-policy': csp, 'access-control-allow-origin': '*' })
    }
    const image = /^\/api\/items\/(\d+)\/image$/.exec(url.pathname)
    if (image) {
      const id = Number(image[1])
      if (!pics.has(id)) pics.set(id, png(48, 64, [40 + (id % 5) * 40, 90, 200 - (id % 4) * 30], [20, 40, 80]))
      return send(200, 'image/png', pics.get(id))
    }
    if (!/^\/api\/\w+$/.test(url.pathname)) return send(404, 'text/plain', 'no')
    let body = ''
    req.on('data', (c) => (body += c))
    req.on('end', () => {
      const { operation, path = {} } = body ? JSON.parse(body) : {}
      switch (operation) {
        case 'listGameLibraries': return json([{ id: 7, name: 'Games', type: 'games' }])
        case 'listGameConsoles': return json(CONSOLES)
        case 'listGames': return json({ items: GAMES, total: GAMES.length })
        case 'getGame': return json(GAMES.find((g) => g.id === Number(path.id)) ?? GAMES[0])
        case 'getGamesScanning': case 'getGamesLibraryScan': return json({ scanning: false })
        case 'getGamesHome': return json({ hero: [], shelves: [], continue: [], recent: GAMES.slice(0, 4), favourites: GAMES.slice(4), favouriteIds: [305, 306], mostPlayed: [] })
        case 'listGamesPlaying': case 'listRecentGames': case 'listOnlineInvites': case 'listGameProfiles': return json([])
        case 'getGamesImport': return json({ scanning: false, review: {}, lookup: { running: false, pending: 0, pictures: 0, total: 0 } })
        case 'getLibraryRefresh': return json({ running: false, pending: 0, pictures: 0, total: 0 })
        case 'reviewGamesLibrary': return json({ scanning: false, lookup: { running: false, pending: 0, pictures: 0, total: 0 }, items: [], counts: {}, total: 0 })
        case 'getGameMetaStatus': return json({ running: false, phase: '', total: 0, pending: 0, matched: 0, byChecksum: 0, pictures: 0, withPoster: 0, withDetails: 0, consoles: {}, paused: [], keysSet: true })
        case 'getGameMetaSources': return json({ sources: [] })
        case 'listPerformanceProfiles': return json({ profiles: [{ id: 'balanced', label: 'Balanced', text: '' }], inUse: 'balanced', chosen: '', recommended: 'balanced' })
        case 'listGameControllers': return json({ layouts: {}, pads: [] })
        case 'getConsoleControls': return json({ console: 'nes', pad: { buttons: [] }, controls: [], targets: [], defaults: { gamepad: {}, keyboard: {}, remote: {}, touch: { portrait: { items: [] }, landscape: { items: [] } }, options: {} }, saved: { keyboard: null, touch: {} }, game: 0, profiles: [], background: {} })
        case 'getGameSettings': return json({ resolved: { values: {}, sources: {}, coreOptions: {}, coreSources: {}, controls: [], presets: [] }, layers: {}, limits: { maxSpeed: 4, rewindBytes: 0, runAhead: false }, console: 'nes', item: 301 })
        case 'getGameSettingsSchema': return json({ settings: [], categories: [], presets: [], levels: [] })
        case 'prepareGame': return json({ state: 'ready', done: 1, total: 1 })
        case 'playGame': return json({ message: 'no games are played in this test' }, 409)
        default: return json({})
      }
    })
  }
}
