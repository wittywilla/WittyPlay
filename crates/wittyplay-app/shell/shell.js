// The window around WittyPlay's views: the host side of the view bridge (module API 7), a chooser
// for the games folders, and nothing else. A view holds no token. It asks, and this asks the app.
'use strict'

const $ = (id) => document.getElementById(id)
const el = (tag, props = {}, ...kids) => {
  const n = Object.assign(document.createElement(tag), props)
  for (const k of kids.flat()) if (k !== null && k !== undefined && k !== false) n.append(k)
  return n
}

const THEME = {
  mode: 'dark',
  tokens: {
    surface: '#14123f', surfaceRaised: '#211f55', text: '#f6f5ff', textMuted: '#c5c2ea', accent: '#4be3c1', onAccent: '#06281f',
    border: '#3d3b72', field: '#2f2d6b', danger: '#ff8c97', focus: '#ffffff', radius: 18,
    font: 'system-ui, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif',
  },
}
const MAX_PARAMS = 4096
const MAX_SAVE = 64 * 1024 * 1024

class Failed extends Error {}

let state = null
/** The views opened so far, the last one shown. */
const stack = []
let askView = async () => false

function toast(text, error = false) {
  const t = el('div', { className: `toast${error ? ' error' : ''}` }, text)
  $('toasts').append(t)
  setTimeout(() => t.remove(), 5000)
}

/** Asks the app, and gives its JSON, or throws what it said is wrong. */
async function ask(method, url, body) {
  const r = await fetch(url, { method, headers: body === undefined ? {} : { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) })
  const a = await r.json().catch(() => ({}))
  if (!r.ok) throw Object.assign(new Failed(a.detail ?? a.title ?? `The app answered ${r.status}`), { problem: a })
  return a
}

/** What the app answered a call with: the route's bytes as an ArrayBuffer, or its JSON. */
async function answered(r) {
  const kind = r.headers.get('content-type') ?? ''
  if (r.ok && !kind.startsWith('application/json')) return r.arrayBuffer()
  return r.json()
}

const bytesOf = (v) => new TextEncoder().encode(JSON.stringify(v) ?? '').length
const badParams = (p) => {
  if (p === undefined) return null
  if (p === null || typeof p !== 'object' || Array.isArray(p)) return 'params is an object'
  if (!Object.values(p).every((v) => ['string', 'number', 'boolean'].includes(typeof v))) return 'params has text, numbers and true or false only'
  return bytesOf(p) > MAX_PARAMS ? 'params is more than 4 KB' : null
}

/** The host's side of the view bridge for one view. */
function bridge(frame, name, params) {
  const { port1: port, port2 } = new MessageChannel()
  let last = 0
  const waiting = new Map()
  const person = state.owner
  const does = {
    hello: () => ({
      api: '7.0', module: state.module, view: name, person: { id: person.id, name: person.name, admin: true },
      app: 'wittyplay', device: 'desktop', platform: state.platform, theme: THEME, locale: navigator.language || 'en',
      ...(params && Object.keys(params).length ? { params } : {}),
    }),
    call: async (p) => {
      let r
      if (p.body instanceof ArrayBuffer || p.body instanceof Blob) {
        const q = new URLSearchParams({ operation: p.operation, path: JSON.stringify(p.path ?? {}), query: JSON.stringify(p.query ?? {}) })
        r = await fetch(`/_app/call/raw?${q}`, { method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: p.body })
      } else {
        r = await fetch('/_app/call', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ operation: p.operation, path: p.path ?? null, query: p.query ?? {}, body: p.body ?? null }) })
      }
      const a = await answered(r)
      if (a instanceof ArrayBuffer) return a
      if (!r.ok) throw Object.assign(new Failed(a.title ?? `${r.status}`), { problem: a })
      if (a.status < 400) return a.body
      throw Object.assign(new Failed(a.body?.title ?? `The call answered ${a.status}`), { problem: a.body })
    },
    theme: () => THEME,
    notify: (p) => toast(String(p.text), p.tone === 'error'),
    navigate: (p) => {
      if ((p.view === undefined) === (p.page === undefined)) throw new Failed('navigate takes a view or a page, not both and not neither')
      const why = badParams(p.params)
      if (why) throw new Failed(why)
      if (p.view) {
        if (!state.views.includes(p.view)) throw new Failed(`There is no view ${p.view}`)
        openView(p.view, p.params ?? {})
      } else if (p.page === 'folders') chooser(false)
      else toast('That page is part of WittyMediaServer, and this app has only the games.')
    },
    play: (p) => {
      if ((p.item === undefined) === (p.stream === undefined)) throw new Failed('play takes an item or a stream, not both and not neither')
      if (p.item === undefined) return toast('Network streams are played by WittyMediaServer, not this app.')
      openView(state.playerView, { item: String(p.item), ...(p.at ? { at: p.at } : {}), ...(p.mini ? { mini: true } : {}) })
    },
    cast: () => ({ cancelled: true }),
    'storage.get': (p) => ask('POST', '/_app/storage', { view: name, op: 'get', key: p.key }),
    'storage.set': (p) => ask('POST', '/_app/storage', { view: name, op: 'set', key: p.key, value: p.value }),
    'storage.remove': (p) => ask('POST', '/_app/storage', { view: name, op: 'remove', key: p.key }),
    'storage.keys': () => ask('POST', '/_app/storage', { view: name, op: 'keys' }),
    'settings.get': () => ask('POST', '/_app/settings', {}),
    'settings.save': (p) => ask('POST', '/_app/settings', { values: p.values }),
    image: (p) => ask('POST', '/_app/image', { item: p.item, kind: p.kind, width: p.width }),
    pickImage: (p) => {
      if (p.kind !== 'logo') throw new Failed('Only logos can be chosen: kind is "logo"')
      return null
    },
    media: (p) => ask('POST', '/_app/media', { view: name, operationId: p.operationId, path: p.path ?? {}, query: p.query ?? {} }),
    socket: (p) => ask('POST', '/_app/socket', { view: name, operationId: p.operationId, path: p.path ?? {}, query: p.query ?? {} }),
    save: async (p) => {
      const text = typeof p.data === 'string'
      const size = text ? new TextEncoder().encode(p.data).length : (p.data?.byteLength ?? p.data?.size)
      if (!/^[^/\\:*?"<>|\u0000-\u001f]{1,120}$/.test(p.name) || p.name === '.' || p.name === '..') throw new Failed('The name has to be a file name with no folder, at most 120 characters')
      if (!text && !(p.data instanceof ArrayBuffer || p.data instanceof Blob)) throw new Failed('The data has to be text, an ArrayBuffer or a Blob')
      if (size > MAX_SAVE) throw new Failed('The file is more than 64 MB')
      const r = await fetch(`/_app/save?${new URLSearchParams({ name: p.name })}`, { method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: text ? new Blob([p.data]) : p.data })
      const a = await r.json().catch(() => ({}))
      if (!r.ok) throw new Failed(a.detail ?? a.title ?? 'The file could not be saved')
      toast(`Saved ${a.name} in Downloads`)
      return { saved: true }
    },
    resize: () => null,
    close: () => (goBack(), null),
  }
  // The host asks the view (back, control), and the view answers true when it handled it. A view that
  // doesn't answer within a second is taken as not having handled it.
  askView = (method, p) => new Promise((ok) => {
    const id = ++last
    const late = setTimeout(() => (waiting.delete(id), ok(false)), 1000)
    waiting.set(id, (r) => (clearTimeout(late), ok(r === true)))
    port.postMessage({ jsonrpc: '2.0', id, method, ...(p && { params: p }) })
  })
  port.onmessage = async ({ data: q }) => {
    if (q?.jsonrpc === '2.0' && q.method === undefined && waiting.has(q.id)) {
      waiting.get(q.id)(q.result)
      waiting.delete(q.id)
      return
    }
    if (q?.jsonrpc !== '2.0' || !Number.isInteger(q.id) || !Object.hasOwn(does, q.method)) return
    try {
      port.postMessage({ jsonrpc: '2.0', id: q.id, result: (await does[q.method](q.params ?? {})) ?? null })
    } catch (e) {
      port.postMessage({ jsonrpc: '2.0', id: q.id, error: { code: -32000, message: e.message, ...(e.problem?.code && { data: e.problem }) } })
    }
  }
  // The frame has no origin to name. Only it gets the port.
  frame.contentWindow.postMessage({ witty: 7 }, '*', [port2])
}

/** Shows a view in a frame of its own: no origin, no token, the features its manifest asks for. */
function openView(name, params = {}, push = true) {
  if (push) stack.push({ name, params })
  const features = (state.features?.[name] ?? []).filter((f) => ['fullscreen', 'gamepad', 'autoplay'].includes(f))
  const frame = el('iframe', {
    title: name,
    sandbox: 'allow-scripts allow-pointer-lock',
    allow: features.join('; '),
    allowFullscreen: features.includes('fullscreen'),
    src: `/view/${state.viewKey}/${encodeURIComponent(name)}/index.html`,
  })
  frame.addEventListener('load', () => bridge(frame, name, params))
  $('stage').replaceChildren(frame)
  // The world of games has a way to the folders of its own, and nothing lies over a game.
  $('gear').hidden = name === state.playerView || name === state.startView
  frame.focus()
}

function goBack() {
  if (stack.length < 2) return
  stack.pop()
  const { name, params } = stack[stack.length - 1]
  openView(name, params, false)
}

/** The person went back (Alt+Left, the mouse's back button): the view may handle it, else it closes. */
async function back() {
  if (!(await askView('back'))) goBack()
}

// ---- The games folders

function chooser(first) {
  const dlg = $('folders')
  let chosen = [...state.folders]
  let browsing = null
  let error = ''
  let busy = false
  const draw = () => {
    const kids = [el('h2', { id: 'folders-title' }, first ? 'Choose your games folder' : 'Games folders')]
    kids.push(el('p', {}, first
      ? 'WittyPlay finds the games in the folders you choose. You can change them later, with Games folders at the top.'
      : 'WittyPlay finds the games in these folders, and the folders inside them.'))
    if (error) kids.push(el('p', { className: 'err', role: 'alert' }, error))
    if (chosen.length) {
      kids.push(el('ul', { 'aria-label': 'Chosen folders' }, chosen.map((p) => el('li', { className: 'row' }, el('span', { className: 'path' }, p),
        el('button', { type: 'button', className: 'btn', onclick: () => { chosen = chosen.filter((c) => c !== p); draw() }, 'aria-label': `Remove ${p}` }, 'Remove')))))
    } else kids.push(el('p', {}, 'No folder chosen yet.'))
    if (browsing) kids.push(picker())
    else kids.push(el('div', { className: 'actions' }, el('button', { type: 'button', className: 'btn', onclick: () => browse('') }, 'Add a folder…')))
    if (state.skipped?.length) {
      kids.push(el('details', {}, el('summary', {}, `${state.skipped.length} game file${state.skipped.length === 1 ? ' was' : 's were'} left out`),
        el('ul', {}, state.skipped.map((s) => el('li', {}, `${s.path}: ${s.why}`)))))
    }
    const actions = el('div', { className: 'actions' })
    if (!first) actions.append(el('button', { type: 'button', className: 'btn', onclick: () => dlg.close() }, 'Cancel'))
    actions.append(el('button', { type: 'button', className: 'btn primary', disabled: busy || !chosen.length, onclick: save }, busy ? 'Saving…' : first ? 'Start' : 'Save'))
    kids.push(actions)
    dlg.replaceChildren(el('div', { className: 'body' }, kids))
  }
  const picker = () => {
    const here = browsing.path
    const items = browsing.places ?? browsing.folders
    const list = el('ul', { 'aria-label': here ? `Folders in ${here}` : 'Places' }, items.map((f) =>
      el('li', {}, el('button', { type: 'button', className: 'entry', onclick: () => browse(f.path) }, f.name))))
    return el('div', { className: 'picker' },
      el('p', { className: 'here' }, here || 'Choose a place to start from'),
      list,
      el('div', { className: 'actions' },
        here ? el('button', { type: 'button', className: 'btn', onclick: () => browse(browsing.parent ?? '') }, 'Up') : null,
        el('button', { type: 'button', className: 'btn', onclick: () => { browsing = null; draw() } }, 'Close'),
        here ? el('button', { type: 'button', className: 'btn primary', onclick: () => { if (!chosen.includes(here)) chosen.push(here); browsing = null; draw() } }, 'Use this folder') : null))
  }
  const browse = async (path) => {
    try {
      browsing = await ask('GET', `/_app/browse?path=${encodeURIComponent(path)}`)
      error = ''
    } catch (e) {
      error = e.message
    }
    draw()
    dlg.querySelector('.picker .entry, .picker button')?.focus()
  }
  const save = async () => {
    busy = true
    error = ''
    draw()
    $('loading').hidden = false
    try {
      state = { ...(await ask('PUT', '/_app/folders', { folders: chosen })), viewKey: state.viewKey }
      dlg.close()
      openView(stack.at(-1)?.name ?? state.startView, stack.at(-1)?.params ?? {}, !stack.length)
    } catch (e) {
      busy = false
      error = e.message
      draw()
    } finally {
      $('loading').hidden = true
    }
  }
  if (first) dlg.addEventListener('cancel', (e) => e.preventDefault())
  dlg.addEventListener('close', () => ($('gear').hidden ? $('stage').querySelector('iframe') : $('gear'))?.focus(), { once: true })
  draw()
  if (!dlg.open) dlg.showModal()
}

// ---- Start

addEventListener('keydown', (e) => {
  if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); back() }
})
addEventListener('mouseup', (e) => { if (e.button === 3) { e.preventDefault(); back() } })
$('gear').addEventListener('click', () => chooser(false))

;(async () => {
  try {
    state = await ask('GET', '/_app/state')
  } catch (e) {
    $('loading').hidden = false
    $('loading').firstElementChild.textContent = `WittyPlay couldn't start: ${e.message}`
    return
  }
  if (state.firstRun) {
    stack.push({ name: state.startView, params: {} })
    chooser(true)
  } else openView(state.startView)
})()
