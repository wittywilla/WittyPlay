// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Game settings for the server (PLAY-630): picture, games at once, the Advanced section, the facts about this server.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { gamingRoutes, gamingView, profilesView, settingsView } from './fixtures/store.mjs'

const open = (routes = {}, more = {}) => () => ({ view: 'store', params: { section: 'gaming' }, routes: { ...gamingRoutes(more), ...routes } })
const puts = (page) => page.calls.filter((c) => c.op === 'putGamingSettings').map((c) => c.body)
const advanced = async (page) => { await page.see('Advanced'); await page.eval("[...document.querySelectorAll('details.gm-adv')].find((d) => d.querySelector('summary').textContent === 'Advanced').open = true") }
/** Leaves a field, as tabbing on does. */
const blur = (page) => page.eval('document.activeElement.blur()')
const value = (page, role, name) => page.find(role, name).then((e) => e.value)

scenario('picture quality and games at once are saved as they are changed', open(), async (page) => {
  await page.choose(/^Picture quality/, 'Data saver')
  await page.called('putGamingSettings')
  await page.type('spinbutton', /^Games at once/, '3')
  await blur(page)
  await page.called('putGamingSettings', { nth: 1 })
  assert.deepEqual(puts(page), [{ gamingQuality: 'low' }, { gamingMaxSessions: '3' }])
  assert.equal((await page.askedFor('notify')).text, 'Saved')
  assert.equal(await value(page, 'combobox', /^Picture quality/), 'Data saver')
})

scenario('every Advanced setting is saved by its own name', open(), async (page) => {
  await advanced(page)
  const numbers = [
    [/^Games on the graphics card at once/, 'gamingMaxGpuSessions', '4'],
    [/^Fastest fast-forward/, 'gamingMaxSpeed', '2.5'],
    [/^Memory for rewind/, 'gamingRewindMB', '64'],
    [/^Space for unpacked games/, 'gamingUnpackGB', '40'],
    [/^UDP port for WebRTC/, 'gamingUdpPort', '40000'],
  ]
  for (const [name, , v] of numbers) { await page.type('spinbutton', name, v); await blur(page) }
  await page.type('textbox', /^Public IP addresses/, '192.0.2.7')
  await blur(page)
  await page.type('textbox', /^STUN servers/, 'stun:stun.example.org:3478')
  await blur(page)
  await page.choose(/^Convert frames on the graphics card/, 'Off: frames come back as they\'re drawn')
  await page.choose(/^Core fixes/, 'Off: every core gets what it would anywhere else')
  await page.choose(/^Internal resolution/, '3×')
  await page.choose(/^Run-ahead/, 'Not allowed')
  await page.choose(/^Game runner/, 'Built in')
  await page.called('putGamingSettings', { nth: 11 })
  await page.settled()
  assert.deepEqual(puts(page), [
    ...numbers.map(([, k, v]) => ({ [k]: v })), { gamingPublicIp: '192.0.2.7' }, { gamingStun: 'stun:stun.example.org:3478' },
    { gamingGpuFrames: '0' }, { gamingCoreFixes: '0' }, { gamingResolution: '3' }, { gamingRunAhead: '0' }, { gamingRunner: 'builtin' },
  ])
  await page.see('A test fix')
})

scenario('the game runner can be any of the three', open(), async (page) => {
  await advanced(page)
  // The separate runner is picked by its value: the view's own words for it name another project.
  const separate = await page.eval("[...document.querySelectorAll('option')].find((o) => o.value === 'retroarch').text.trim()")
  for (const o of [separate, 'Built in', 'Automatic']) await page.choose(/^Game runner/, o)
  await page.called('putGamingSettings', { nth: 2 })
  assert.deepEqual(puts(page).map((b) => b.gamingRunner), ['retroarch', 'builtin', 'auto'])
})

scenario('a field that is only visited saves nothing', open({}, { settings: { gamingStun: 'stun:stun.example.org:3478' } }), async (page) => {
  await advanced(page)
  for (const [role, name] of [['spinbutton', /^Space for unpacked games/], ['spinbutton', /^UDP port/], ['textbox', /^Public IP/], ['textbox', /^STUN/], ['spinbutton', /^Games at once/], ['spinbutton', /^Fastest/]]) {
    const el = await page.find(role, name)
    await page.on(el.id, 'function () { this.focus(); this.blur() }')
  }
  await page.settled()
  assert.deepEqual(puts(page), [])
})

scenario('a refused value says why, and the rest of the page stays', open({ putGamingSettings: () => problem(400, 'PLAY400', 'that value is not valid for gamingUdpPort') }), async (page) => {
  await advanced(page)
  await page.type('spinbutton', /^UDP port/, '70000')
  await blur(page)
  assert.equal((await page.askedFor('notify')).text, 'that value is not valid for gamingUdpPort')
})

scenario('the facts say what runs the games, the encoders, the card and the folders', open(), async (page) => {
  await advanced(page)
  const facts = await page.until('the facts', () => page.eval("document.querySelector('dl.gaming-facts')?.innerText"))
  assert.match(facts, /Game runner\s+wittyplay-game-runner/)
  assert.match(facts, /Encoders\s+The processor/)
  assert.match(facts, /Graphics card\s+Test graphics card/)
  assert.match(facts, /Games running\s+1/)
  assert.match(facts, /Cores folder\s+\/data\/cores/)
  assert.match(facts, /BIOS folder\s+\/data\/bios/)
  await page.see('Other cores found')
  await page.see('Test loose core')
})

scenario('a server without a runner or a card says so', open({ getGaming: gamingView({ runner: '', gpu: { name: '', error: 'No graphics card was found' } }) }), async (page) => {
  await advanced(page)
  await page.see('Missing from this install')
  await page.see('None this server can use')
  await page.see('No graphics card was found.')
})

scenario('the unpacked games can be emptied', open({ clearUnpacked: { unpackedBytes: 0 } }), async (page) => {
  await advanced(page)
  await page.see('In use now: 2.0 GB.')
  await page.click('button', 'Empty it now')
  await page.called('clearUnpacked')
  assert.equal((await page.askedFor('notify')).text, 'Emptied. Games unpack again when next played')
  await page.gone('In use now')
  await page.none('button', 'Empty it now')
})

scenario('the profile fills in what nobody set, and My game settings opens in the app', open({ listPerformanceProfiles: profilesView('lightest') }), async (page) => {
  await advanced(page)
  await page.see('From the profile: data saver')
  await page.see('From the profile: native')
  await page.see('From the profile: not allowed')
  assert.equal(await page.eval("document.querySelector('input[placeholder=\"1\"]') !== null"), true, 'games at once comes from the profile')
  await page.click('link', 'Open My game settings')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'preferences' })
})

{
  let chosen = 'auto'
  const encoders = () => [['a_test', 'Test encoder A'], ['b_test', 'Test encoder B']].map(([name, label]) => ({ name, label, on: chosen === 'auto' || chosen.split(',').includes(name) }))
  scenario('each hardware encoder can be turned off and on for games', open({
    getGaming: () => gamingView({ encoders: encoders() }),
    putGamingSettings: ({ body }) => { chosen = body.hwEncoders; return settingsView(body) },
  }), async (page) => {
    await advanced(page)
    for (const [name, on] of [['Test encoder A', 'b_test'], ['Test encoder B', 'none'], ['Test encoder B', 'b_test'], ['Test encoder A', 'auto']]) {
      const before = puts(page).length
      await page.click('switch', name)
      await page.called('putGamingSettings', { nth: before })
      assert.deepEqual(puts(page).at(-1), { hwEncoders: on })
      await page.settled()
    }
  })
}
