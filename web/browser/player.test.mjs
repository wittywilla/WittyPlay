// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The player, with a game on it: asking before a saved state is replaced (PLAY-524), pausing on a
// hidden tab (PLAY-530), the numbers over the picture (PLAY-531) and the screenshot shortcut (PLAY-532).
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { GAMEPAD, playing } from './fixtures/player.mjs'

const actions = (page, type) => page.calls.filter((c) => c.op === 'actPlay' && c.body.type === type).map((c) => c.body)

/** Waits for the game's picture to be on the page. */
async function started(page) {
  await page.until('the game is playing', () => page.eval("!!document.querySelector('.wp-media') && !document.querySelector('.wp-status')"))
}
const menu = async (page) => { await page.click('button', 'Game menu') }

scenario('a game starts and its picture is on the page', playing(), async (page) => {
  await started(page)
  assert.deepEqual((await page.called('playGame')).body, { resume: false, safeMode: false, client: 'browser' })
  assert.equal(await page.eval("document.querySelector('.wp-media').width"), 256)
})

scenario('saving over a saved state asks first, and Cancel keeps it', playing(), async (page) => {
  await started(page)
  await menu(page)
  await page.click('button', /^Save\s*Choose a slot/)
  await page.click('button', /Before the boss/)
  await page.see('Replace “Before the boss”?')
  await page.settled()
  assert.deepEqual(actions(page, 'save'), [], 'nothing is saved before the answer')
  await page.click('button', 'Cancel')
  await page.gone('Replace “Before the boss”?')
  await page.settled()
  assert.deepEqual(actions(page, 'save'), [])
})

scenario('saving over a saved state saves once Replace is chosen', playing(), async (page) => {
  await started(page)
  await menu(page)
  await page.click('button', /^Save\s*Choose a slot/)
  await page.click('button', /Before the boss/)
  await page.click('button', 'Replace')
  const call = await page.called('actPlay', { where: (c) => c.body.type === 'save' })
  assert.equal(call.path.sid, 's1')
  assert.equal(call.body.slot, 1)
  await page.see('Saved “')
})

scenario('with “ask before replacing” off, a saved state is replaced at once', playing({ values: { 'states.confirm': false } }), async (page) => {
  await started(page)
  await menu(page)
  await page.click('button', /^Save\s*Choose a slot/)
  await page.click('button', /Before the boss/)
  const call = await page.called('actPlay', { where: (c) => c.body.type === 'save' })
  assert.equal(call.body.slot, 1)
  assert.ok(!(await page.text()).includes('Replace “'))
})

scenario('the game pauses when the tab is hidden and goes on when it is seen', playing(), async (page) => {
  await started(page)
  await page.settled()
  const before = actions(page, 'pause').length
  await page.hide()
  await page.until('a pause', () => actions(page, 'pause').slice(before).some((b) => b.on === true))
  await page.show()
  await page.until('going on', () => actions(page, 'pause').at(-1).on === false)
})

scenario('with “pause hidden” off, a hidden tab does not pause the game', playing({ values: { 'emulation.pauseHidden': false } }), async (page) => {
  await started(page)
  await page.settled()
  await page.hide()
  await page.settled()
  await page.show()
  await page.settled()
  assert.deepEqual(actions(page, 'pause').filter((b) => b.on), [])
})

const EVERY = ['fps', 'gameFps', 'stages', 'latency', 'encode', 'bitrate', 'dropped', 'resolution', 'core']
const only = (...on) => Object.fromEntries([['osd.on', true], ...EVERY.map((k) => ['osd.' + k, on.includes(k)])])
const osd = (page) => page.eval("document.querySelector('.wp-osd')?.innerText ?? ''")

scenario('no numbers are over the picture unless turned on', playing(), async (page) => {
  await started(page)
  assert.equal(await page.eval("!!document.querySelector('.wp-osd')"), false)
  assert.ok(!page.calls.some((c) => c.op === 'getPlayStats'), 'and none are asked for')
})

for (const [number, shows] of [
  ['fps', /\d+ fps shown/],
  ['gameFps', /60 fps game/],
  ['stages', /finished frame to screen/],
  ['encode', /4\.2 ms encode/],
  ['bitrate', /(kbit|Mbit)\/s/],
  ['dropped', /Dropped: 3 at the server/],
  ['resolution', /256×224/],
  ['core', /Test core[\s\S]*ws-jpeg, test-encoder/],
]) {
  scenario(`the number “${number}” is shown when it is on, and only it`, playing({ values: only(number) }), async (page) => {
    await started(page)
    await page.until(`the ${number} number`, async () => shows.test(await osd(page)))
    const text = await osd(page)
    for (const [other, pattern] of [['gameFps', /fps game/], ['bitrate', /bit\/s/], ['dropped', /Dropped/], ['resolution', /256×224/], ['encode', /ms encode/]]) {
      if (other !== number && !(number === 'stages' && other === 'encode')) assert.doesNotMatch(text, pattern, `${other} is off`)
    }
  })
}

// Over a socket there is no round trip to measure in the browser, so the delay number has nothing to say.
scenario('the network delay is left out where the connection measures none', playing({ values: only('latency') }), async (page) => {
  await started(page)
  await page.called('getPlayStats', { nth: 1 })
  assert.doesNotMatch(await osd(page), /round trip/)
})

const where = (page) => page.eval(`(() => {
  const o = document.querySelector('.wp-osd'), r = o.getBoundingClientRect()
  return { v: r.top + r.height / 2 < innerHeight / 2 ? 't' : 'b', h: r.left + r.width / 2 < innerWidth / 2 ? 'l' : 'r', size: parseFloat(getComputedStyle(o).fontSize) }
})()`)

for (const corner of ['tl', 'tr', 'bl', 'br']) {
  scenario(`the numbers stand in the ${corner} corner`, playing({ values: { ...only('gameFps'), 'osd.corner': corner } }), async (page) => {
    await started(page)
    await page.see('fps game')
    const at = await where(page)
    assert.equal(at.v + at.h, corner)
  })
}

const sizes = {}
for (const size of ['small', 'normal', 'large']) {
  scenario(`the numbers are written ${size}`, playing({ values: { ...only('gameFps'), 'osd.size': size } }), async (page) => {
    await started(page)
    await page.see('fps game')
    sizes[size] = (await where(page)).size
    if (size === 'large') assert.ok(sizes.small < sizes.normal && sizes.normal < sizes.large, JSON.stringify(sizes))
  })
}

const kept = async (page) => {
  const call = await page.called('keepPlayScreenshot')
  assert.deepEqual(call.path, { sid: 's1' })
  await page.see('Screenshot kept in Memories')
}

scenario('F8 takes a screenshot and keeps it in memories', playing(), async (page) => {
  await started(page)
  await page.press('F8')
  await kept(page)
})

scenario('the screenshot key is the one chosen in the settings', playing({ values: { 'hotkeys.key.screenshot': 'F9' } }), async (page) => {
  await started(page)
  await page.press('F8')
  await page.settled()
  assert.ok(!page.calls.some((c) => c.op === 'keepPlayScreenshot'))
  await page.press('F9')
  await kept(page)
})

scenario('a controller’s shortcut button and the screenshot button take one', playing({ init: GAMEPAD }), async (page) => {
  await started(page)
  await page.see('Test controller')
  // Select held, then the right stick pressed. The controller is read once a frame.
  const frames = 'new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(r))))'
  await page.eval(`window.__buttons.add(8), ${frames}`)
  await page.eval(`window.__buttons.add(11), ${frames}`)
  await page.eval(`window.__buttons.clear(), ${frames}`)
  await kept(page)
})

scenario('the game menu takes a screenshot too', playing(), async (page) => {
  await started(page)
  await menu(page)
  await page.click('button', /^Screenshot/)
  await kept(page)
})

scenario('a screenshot the game cannot give is said so', playing({ routes: { keepPlayScreenshot: problem(409, 'PLAY409', 'The game gave no picture to keep.') } }), async (page) => {
  await started(page)
  await page.press('F8')
  await page.see('The game gave no picture to keep.')
})

// ---- files the player saves ----

scenario('a save state is saved from the game menu, from its own file route', playing({ routes: { exportGameSave: { contentType: 'application/octet-stream', base64: Buffer.from('made-up state').toString('base64') } } }), async (page) => {
  await started(page)
  await menu(page)
  await page.click('button', /^Save\s*Choose a slot/)
  await page.click('button', 'Rename, download or delete…')
  await page.click('button', 'Download Before the boss')
  const file = await page.savedFile()
  assert.deepEqual([file.name, file.operationId, file.text], ['Before the boss.wpstate', 'exportGameSave', 'made-up state'])
})

scenario('a recorded clip is kept in Memories as a video', playing({ live: true, routes: { keepGameClip: { ok: true } } }), async (page) => {
  await started(page)
  await menu(page)
  await page.click('button', /^More/)
  await page.click('button', /^Record a clip/)
  await page.see('Recording, for up to a minute')
  // A recorder hands over what it has once a second.
  await page.eval('new Promise((r) => setTimeout(r, 1500))')
  await menu(page)
  // The menu opens where it was left, or at its first page.
  if (!(await page.all('button', /^Stop the clip/)).length) await page.click('button', /^More/)
  await page.click('button', /^Stop the clip/)
  const kept = await page.called('keepGameClip')
  assert.deepEqual(kept.path, { id: '301' })
  assert.match(kept.body.file.type, /^video\/webm/)
  assert.ok(kept.body.file.size > 100, `${kept.body.file.size} bytes`)
  await page.see('Clip kept in Memories')
})
