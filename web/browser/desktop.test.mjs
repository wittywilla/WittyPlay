// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A game shown through its emulator's own desktop (PLAY-342, PLAY-500): the picture, the keys and the pointer, the
// controllers beside them, a connection that drops, and the game's end.
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { GAMEPAD } from './fixtures/player.mjs'
import { COLOUR, HEIGHT, onDesktop, StandIn, TICKET, WIDTH } from './fixtures/rfb.mjs'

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
