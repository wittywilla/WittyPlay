// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Changing core during a game (PLAY-646): More → Core options in the game menu open the picker, and a change asks whether to
// restart now or keep playing. The stream is made up: one drawn picture over the game's WebSocket, and no sound.
import assert from 'node:assert/strict'
import { scenario } from './driver.mjs'
import { png } from './png.mjs'
import { everyView } from './fixtures/views.mjs'
import { gamingConsoles, support } from './fixtures/store.mjs'

const PICTURE = Buffer.concat([Buffer.from([2]), png(64, 48)]) // MSG_JPEG, then the picture
const choice = (id, name) => ({ id, name, license: 'MIT', installed: true, source: 'installed', support: support('cpu') })

const play = () => {
  let chosen = ''
  const base = everyView('player')
  const core = () => ({ console: 'nes', choice: chosen, effective: chosen || 'testcore-a', canDownload: true, choices: [choice('testcore-a', 'Test core A1'), choice('testcore-a2', 'Test core A2')] })
  const session = { id: 's1', itemId: 301, title: 'Test game', console: 'nes', core: 'Test core A1', width: 64, height: 48, aspect: 1.333, fps: 60, sampleRate: 48000, resumed: false, modes: [{ id: 'ws-jpeg', video: ['jpeg'], audio: 'pcm', input: 'socket' }], maxSpeed: 4 }
  return {
    ...base,
    params: { item: '301' },
    sockets: { openPlayStreamSocket: (socket) => socket.once('message', () => socket.send(PICTURE)) },
    routes: {
      ...base.routes, listGameConsoles: gamingConsoles(), stopPlay: { ok: true },
      playGame: session, getPlay: session, actPlay: { ok: true },
      getGameCoreOptions: { core: 'testcore-a', coreName: 'Test core A1', known: true, options: [], values: {}, sources: {}, running: {}, ignored: [], controls: [] },
      listGameSaves: [{ slot: 0, core: 'Test core A1', updatedAt: 1_700_000_000, size: 10, hasThumb: false }],
      getGameCore: core, putGameCore: ({ body }) => { chosen = body.core; return { core: body.core } },
    },
  }
}

const toPicker = async (page) => {
  await page.click('button', 'Game menu')
  await page.click('button', /^More/)
  await page.click('button', /^Core options/)
  await page.click('button', 'Change core')
  await page.see('Core for')
}
const starts = (page) => page.calls.filter((c) => c.op === 'playGame')

scenario('keeping playing leaves the game as it is, the choice saved for next time', play, async (page) => {
  await toPicker(page)
  await page.click('radio', /^Test core A2/)
  assert.deepEqual((await page.called('putGameCore')).body, { core: 'testcore-a2' })
  await page.see('Restart on Test core A2?')
  await page.see('In-game saves stay')
  await page.see('Save states stay with their core')
  await page.see('Your save states made with Test core A1, including where you left off, only load in that core.')
  await page.click('button', 'Keep playing')
  await page.none('dialog', 'Restart on Test core A2?')
  await page.settled()
  assert.equal(starts(page).length, 1)
})

scenario('restarting now starts the game again from the beginning, not from where it was', play, async (page) => {
  await toPicker(page)
  await page.click('radio', /^Test core A2/)
  await page.click('button', 'Restart now')
  await page.called('playGame', { nth: 1 })
  assert.equal(starts(page)[1].body.resume, false)
  assert.equal(starts(page)[1].body.safeMode, false)
})
