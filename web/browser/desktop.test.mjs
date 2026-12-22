// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game shown through its emulator's own desktop (PLAY-342, PLAY-500): the picture, the keys and the pointer, the
// controllers beside them, a connection that drops, and the game's end.
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { GAMEPAD, settings } from './fixtures/player.mjs'
import { COLOUR, HEIGHT, HZ, onDesktop, StandIn, TICKET, WIDTH } from './fixtures/rfb.mjs'

const SCREEN = /^Test game 1, in Test emulator$/

/** Waits for the desktop's picture to be on the page, and gives its place. */
const drawn = (page) => page.until('the desktop’s picture', () => page.eval(`(() => {
  const c = document.querySelector('.wp-emu-desk canvas')
  if (!c || c.closest('[inert]') || c.width !== ${WIDTH}) return null
  const p = c.getContext('2d').getImageData(${WIDTH / 2}, ${HEIGHT / 2}, 1, 1).data
  if (p[0] !== ${COLOUR[0]} || p[1] !== ${COLOUR[1]} || p[2] !== ${COLOUR[2]}) return null
  const r = c.getBoundingClientRect(), box = document.querySelector('.wp-emu-desk').getBoundingClientRect()
  return { x: r.x, y: r.y, width: r.width, height: r.height, box: { width: box.width, height: box.height } }
})()`))

const one = new StandIn()
scenario('an emulator’s own desktop is drawn, and takes a key and a click', onDesktop(one), async (page) => {
  const at = await drawn(page)
  assert.deepEqual(one.connections[0].path, { sid: 'd1', ticket: TICKET })
  // As large as the window lets it be, in its own shape.
  const scale = Math.min(at.box.width / WIDTH, at.box.height / HEIGHT)
  assert.ok(Math.abs(at.width - WIDTH * scale) < 2 && Math.abs(at.height - HEIGHT * scale) < 2, JSON.stringify(at))

  // It has the keyboard from the start.
  await page.press('a')
  await page.until('the key press', () => one.keys.length >= 2)
  assert.deepEqual(one.keys, [{ down: true, key: 0x61 }, { down: false, key: 0x61 }])
  await page.press('Escape')
  await page.until('Escape', () => one.keys.some((k) => k.key === 0xff1b && !k.down))

  await page.click('application', SCREEN)
  const press = await page.until('the click', () => one.pointers.find((p) => p.buttons === 1))
  assert.ok(Math.abs(press.x - WIDTH / 2) <= 1 && Math.abs(press.y - HEIGHT / 2) <= 1, JSON.stringify(press))
  await page.until('the button to be let go', () => one.pointers.at(-1).buttons === 0)
  assert.deepEqual(one.wrong, [])
  await page.shot('desktop')
})

const two = new StandIn()
scenario('the keyboard can leave the desktop, and Back asks and then ends the game', onDesktop(two), async (page) => {
  await drawn(page)
  await page.press('m', { ctrl: true, alt: true })
  await page.until('the bar to have the focus', () => page.eval("document.querySelector('.wp-emu-bar').contains(document.activeElement)"))
  assert.ok(!two.keys.some((k) => k.key === 0x6d), 'the shortcut is the page’s own')
  const held = two.keys.filter((k) => k.down).map((k) => k.key)
  await page.until('every key to be let go', () => held.every((key) => two.keys.some((k) => k.key === key && !k.down)))
  await page.click('button', /Back/)
  await page.find('alertdialog', 'Stop this game?')
  assert.equal(page.calls.filter((c) => c.op === 'stopDockerSession').length, 0, 'nothing ends before the answer')
  await page.click('button', 'Stop the game')
  await page.called('stopDockerSession')
  await page.askedFor('navigate')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'stopDockerSession').length, 1, 'it is ended once')
})

const three = new StandIn()
scenario('a desktop whose connection drops comes back by itself', onDesktop(three), async (page) => {
  await drawn(page)
  three.last.close()
  await page.until('another connection', () => three.connections.length === 2)
  await drawn(page)
  await page.press('b')
  await page.until('the key press', () => three.keys.some((k) => k.key === 0x62))
  assert.equal(page.calls.filter((c) => c.op === 'playGameEmulator').length, 1, 'the game is the same one')
})

const four = new StandIn()
scenario('a game that has ended says so, and isn’t stopped again', onDesktop(four), async (page) => {
  await drawn(page)
  four.last.send(JSON.stringify({ type: 'ended', code: 'no-session', text: 'The emulator closed.' }))
  await page.see('The emulator closed.')
  await page.settled()
  assert.equal(four.connections.length, 1, 'nothing is tried again')
  await page.click('button', /Back/)
  await page.askedFor('navigate')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'stopDockerSession').length, 0)
})

const five = new StandIn()
const pads = []
scenario('a controller plays beside the desktop, and a key doesn’t go twice', onDesktop(five, {
  init: GAMEPAD,
  sockets: { desktopInputSocket: (socket, { path }) => { assert.deepEqual(path, { sid: 'd1' }); socket.on('message', (m) => pads.push(m)) } },
}), async (page) => {
  await drawn(page)
  await page.press('a')
  await page.until('the key press', () => five.keys.length >= 2)
  await page.settled()
  assert.equal(pads.length, 0, 'a key is the desktop’s alone')
  await page.eval('window.__buttons.add(8)')
  await page.until('the button', () => pads.some((m) => m[0] === 0 && m.readUInt16LE(1) !== 0))
  await page.eval('window.__buttons.delete(8)')
  await page.until('letting go', () => pads.at(-1).readUInt16LE(1) === 0)
})

const six = new StandIn()
scenario('on a touch screen, the on-screen keyboard types on the desktop', onDesktop(six, {
  init: "const real = window.matchMedia.bind(window); window.matchMedia = (q) => (q === '(any-pointer: coarse)' ? { matches: true, addEventListener() {}, removeEventListener() {} } : real(q))",
}), async (page) => {
  await drawn(page)
  await page.click('button', 'Keyboard')
  await page.until('the field to have the focus', () => page.eval("document.activeElement.getAttribute('aria-label') === 'Type into Test emulator'"))
  await page.b.send('Input.insertText', { text: 'hé' }, page.frame)
  await page.press('Backspace')
  await page.until('the keys', () => six.keys.length >= 6)
  assert.deepEqual(six.keys.filter((k) => k.down).map((k) => k.key), [0x68, 0xe9, 0xff08])
})

const seven = new StandIn()
scenario('a paused desktop says so, and goes on where it was', onDesktop(seven), async (page) => {
  await drawn(page)
  await page.click('button', 'Pause')
  await page.called('pauseDockerSession')
  await page.click('button', 'Resume')
  await page.called('resumeDockerSession')
  await drawn(page)
  assert.equal(seven.connections.length, 1)
})

const eight = new StandIn()
scenario('in full screen the picture has the whole screen, and the controls come when asked for', onDesktop(eight), async (page) => {
  await drawn(page)
  await page.click('button', 'Full screen')
  await page.until('full screen', () => page.eval('!!document.fullscreenElement'))
  const box = () => page.eval("(() => { const r = document.querySelector('.wp-emu-desk').getBoundingClientRect(); return r.height - innerHeight })()")
  await page.until('the picture to have all of it', async () => Math.abs(await box()) < 1)
  await page.click('application', SCREEN)
  await page.press('m', { ctrl: true, alt: true })
  await page.until('the bar to have the focus', () => page.eval("document.querySelector('.wp-emu-bar').contains(document.activeElement)"))
  await page.shot('desktop-full')
})

// Keeps what the page gives the browser to play, and how loud. The browser itself is muted (driver.mjs).
const LISTEN = `
  window.__heard = []
  window.__gains = []
  const copy = AudioBuffer.prototype.copyToChannel
  AudioBuffer.prototype.copyToChannel = function (data, channel) { if (channel === 0) window.__heard.push(...data); return copy.apply(this, arguments) }
  const gain = BaseAudioContext.prototype.createGain
  BaseAudioContext.prototype.createGain = function () { const g = gain.apply(this, arguments); window.__gains.push(g); return g }
`
/** Waits for a third of a second of sound that is the tone. */
const tone = async (page) => {
  await page.eval('window.__heard.length = 0')
  await page.until('the sound', () => page.eval('window.__heard.length > 24000'))
  const hz = await page.eval(`(() => {
    const a = window.__heard.slice(8000, 24000)
    let n = 0
    for (let i = 1; i < a.length; i++) if (a[i - 1] < 0 && a[i] >= 0) n++
    return (n * 48000) / a.length
  })()`)
  assert.ok(Math.abs(hz - HZ) < 10, `the tone is ${HZ} Hz, and ${hz} was heard`)
}
const loudness = { getGameSettings: settings({ 'audio.volume': 0.4 }), putGameSettings: settings({}) }

const nine = new StandIn()
scenario('a desktop’s sound is played, and nothing is asked for while it’s muted or paused', onDesktop(nine, { init: LISTEN, routes: loudness }), async (page) => {
  await drawn(page)
  await tone(page)
  assert.deepEqual([nine.sounds.length, nine.sounds[0].path, nine.sounds[0].query], [1, { sid: 'd1', ticket: TICKET }, { as: 'opus' }])
  assert.ok(Math.abs(await page.eval('window.__gains[0].gain.value') - 0.4) < 0.001, 'as loud as the person’s other games')

  await page.click('button', 'Mute')
  await page.until('the sound to be let go', () => !nine.sounds[0].open)
  assert.deepEqual((await page.called('putGameSettings')).body, { level: 'person', settings: { 'audio.volume': 0.4, 'audio.mute': true }, coreOptions: {} })
  await page.click('button', 'Mute')
  await tone(page)
  assert.equal(nine.sounds.length, 2)

  await page.click('button', 'Pause')
  await page.until('the sound to be let go', () => !nine.sounds[1].open)
  await page.click('button', 'Resume')
  await tone(page)
  assert.equal(nine.sounds.length, 3)

  // The volume is a slider the keys move.
  await page.eval("document.querySelector('.wp-emu-bar input[type=range]').focus()")
  await page.press('ArrowRight')
  await page.until('it to be louder', () => page.eval('Math.abs(window.__gains[0].gain.value - 0.45) < 0.001'))
  const kept = await page.called('putGameSettings', { where: (c) => c.body.settings['audio.volume'] === 0.45 })
  assert.equal(kept.body.settings['audio.mute'], false)
  await page.shot('desktop-sound')
})

const ten = new StandIn()
scenario('the sound comes back after a connection that drops, the desktop’s or its own', onDesktop(ten, { init: LISTEN }), async (page) => {
  await drawn(page)
  await tone(page)
  ten.last.close()
  await page.until('another connection', () => ten.connections.length === 2)
  await drawn(page)
  await page.until('the sound to be asked for again', () => ten.sounds.length === 2)
  await tone(page)
  ten.sounds[1].socket.close()
  await page.until('the sound to be asked for again', () => ten.sounds.length === 3)
  await tone(page)
  assert.equal(ten.connections.length, 2, 'the picture stayed')
})

const eleven = new StandIn()
scenario('someone who muted their games hears none of a desktop’s sound', onDesktop(eleven, { init: LISTEN, routes: { ...loudness, getGameSettings: settings({ 'audio.mute': true }) } }), async (page) => {
  await drawn(page)
  await page.until('Mute to be on', () => page.eval("[...document.querySelectorAll('.wp-emu-bar button')].some((b) => b.textContent === 'Mute' && b.getAttribute('aria-pressed') === 'true')"))
  await page.settled()
  assert.equal(eleven.sounds.length, 0)
  await page.click('button', 'Mute')
  await tone(page)
})

const twelve = new StandIn()
scenario('a browser that can’t decode Opus gets plain samples', onDesktop(twelve, { init: `${LISTEN}; delete window.AudioDecoder` }), async (page) => {
  await drawn(page)
  await tone(page)
  assert.deepEqual(twelve.sounds.map((s) => s.query), [{ as: 'pcm' }])
})

// A browser that plays nothing before the page has been pressed.
const WAITS = `${LISTEN}
  let pressed = false
  addEventListener('pointerdown', () => { pressed = true }, true)
  window.AudioContext = class extends AudioContext {
    constructor(o) { super(o); super.suspend() }
    resume() { return pressed ? super.resume() : Promise.reject(new Error('not yet')) }
  }
`
const thirteen = new StandIn()
scenario('where the browser waits for a press, the player asks for one, and no sound is asked for before it', onDesktop(thirteen, { init: WAITS }), async (page) => {
  await drawn(page)
  await page.see('Tap to turn the sound on')
  assert.equal(thirteen.sounds.length, 0)
  await page.click('button', 'Tap to turn the sound on')
  await tone(page)
  await page.gone('Tap to turn the sound on')
  assert.equal(thirteen.sounds.length, 1)
})
