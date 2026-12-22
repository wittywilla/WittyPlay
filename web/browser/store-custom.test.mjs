// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Custom cores (PLAY-631): turning them on with the password, staging and approving a core, rolling back and approving
// again, and custom consoles. The answers have the shapes of crates/wittyplay/src/api/custom.rs and custom.rs.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { customStatus, gamingRoutes } from './fixtures/store.mjs'

// A made-up password, for this made-up host only.
const PASSWORD = 'test-only-password'
const SHA = 'b'.repeat(64)
const OLD = 'c'.repeat(64)

const report = (more = {}) => ({
  id: 'testcore-custom', file: 'testcore_libretro.so', size: 3_145_728, sha256: SHA, binary: { os: 'linux', arch: 'amd64' }, arch: 'x86-64', name: 'Test custom core', version: '1.2',
  extensions: ['tc'], needsGpu: 'no', bios: [{ file: 'testbios/x.bin', desc: 'Test BIOS', required: true, present: false }], biosKnown: true,
  license: 'MIT', licenseSource: 'info', warnings: ['This build is old.'], consoles: ['nes'], source: 'upload', ...more,
})
const core = (more = {}) => ({
  id: 'testcore-custom', name: 'Test custom core', version: '1.2', sha256: SHA, size: 3_145_728, license: 'MIT', licenseSource: 'info', consoles: ['nes'], defaultFor: [], source: 'upload',
  addedBy: 'Alex', addedAt: 1_700_000_000, updatedAt: 1_700_000_000, report: report(), state: { state: 'ok' }, versions: [{ sha256: SHA, version: '1.2', addedAt: 1_700_000_000, current: true }],
  plays: { starts: 3, failures: 1, seconds: 7200 }, running: 0, ...more,
})
const console_ = { id: 'custom-test', name: 'Test box', short: 'TB', extensions: ['.tb'], aliases: [], games: 2, libraries: 1 }

const on = (more = {}) => customStatus({ enabled: true, ...more })
const open = (status = customStatus(), routes = {}) => () => ({ view: 'store', params: { section: 'gaming' }, routes: { ...gamingRoutes({ custom: status }), ...routes } })
const password = (page, value = PASSWORD) => page.type('textbox', 'Your password', value)
const count = (page, op) => page.calls.filter((c) => c.op === op).length

scenario('turning custom cores on takes the password, and Cancel turns nothing on', open(customStatus(), {
  putCustomEnabled: ({ body }) => ({ enabled: body.enabled }),
}), async (page) => {
  await page.see('Off by default on every server.')
  await page.click('switch', 'Allow custom cores')
  await page.see('Allow custom cores?')
  await page.see('A core is a program, and it runs on this server whenever someone plays.')
  assert.equal((await page.find('button', 'Turn on')).disabled, true, 'no password, no turning on')
  await page.click('button', 'Cancel', { within: ['dialog', 'Allow custom cores?'] })
  await page.none('dialog', 'Allow custom cores?')
  assert.equal(count(page, 'putCustomEnabled'), 0)
  await page.click('switch', 'Allow custom cores')
  await password(page)
  await page.click('button', 'Turn on')
  const c = await page.called('putCustomEnabled')
  assert.deepEqual(c.body, { enabled: true, password: PASSWORD })
  assert.equal((await page.askedFor('notify')).text, 'Custom cores turned on')
  await page.called('getCustomCores', { nth: 1 })
})

scenario('a wrong password keeps them off and says why', open(customStatus(), {
  putCustomEnabled: () => problem(403, 'PLAY403', 'That password is not right.'),
}), async (page) => {
  await page.click('switch', 'Allow custom cores')
  await password(page, 'test-wrong')
  await page.click('button', 'Turn on')
  await page.see('That password is not right.')
})

scenario('turning them off needs no password', open(on(), { putCustomEnabled: { enabled: false } }), async (page) => {
  await page.click('switch', 'Allow custom cores')
  assert.deepEqual((await page.called('putCustomEnabled')).body, { enabled: false })
  assert.equal((await page.askedFor('notify')).text, 'Custom cores turned off')
})

scenario('a machine that has not allowed them says how to, and the switch is off', open(customStatus({ canEnable: false, needsSwitch: true })), async (page) => {
  await page.see('whoever runs the machine has to allow them first')
  assert.equal((await page.find('switch', 'Allow custom cores')).disabled, true)
})

scenario('a machine kept locked says so', open(customStatus({ canEnable: false, locked: true })), async (page) => {
  await page.see('Whoever runs this machine has kept this off')
})

const stageRoutes = (more = {}) => ({
  stageCustomUpload: { token: 'tok1', report: report(), replaces: '' },
  approveCustomStaged: core(),
  cancelCustomStaged: { ok: true },
  ...more,
})

scenario('a core is uploaded with the password, read back, and approved with its consoles and licence', open(on(), stageRoutes()), async (page) => {
  await page.click('button', 'Add a core')
  await page.see('This server is Linux (x86-64)')
  await page.see('This adds a program to your server.')
  assert.equal((await page.find('button', 'Test this core')).disabled, true)
  await page.chooseFile('input[type=file][accept=".so,.zip"]', 'testcore_libretro.so', 'not a real core')
  await password(page)
  await page.click('button', 'Test this core')
  const up = await page.called('stageCustomUpload')
  assert.deepEqual(up.query, { password: PASSWORD, name: 'testcore_libretro.so' })
  assert.equal(up.body.file.text, 'not a real core')
  await page.see('It loaded in the sandbox')
  await page.see('MIT, according to its info file')
  await page.see('Test BIOS')
  await page.see('not here yet')
  await page.see('This build is old.')
  await page.see(SHA)
  assert.equal((await page.find('button', 'Add this core')).disabled, true, 'nothing runs before it is understood')
  await page.click('checkbox', /^Use by default/)
  await page.type('textbox', /^Correct or fill this in/, 'GPL-3.0')
  await page.see('GPL-3.0, as you entered it')
  await page.click('checkbox', /^I understand this runs as code/)
  await page.click('button', 'Add this core')
  const a = await page.called('approveCustomStaged')
  assert.deepEqual(a.path, { token: 'tok1' })
  assert.deepEqual(a.body, { acknowledged: true, name: 'Test custom core', consoles: ['nes'], defaultFor: ['nes'], license: 'GPL-3.0', id: 'testcore-custom' })
  assert.equal((await page.askedFor('notify')).text, 'Test custom core added')
  await page.called('getCustomCores', { nth: 1 })
})

scenario('leaving the review cancels the test', open(on(), stageRoutes()), async (page) => {
  await page.click('button', 'Add a core')
  await page.chooseFile('input[type=file][accept=".so,.zip"]', 'testcore_libretro.so', 'x')
  await password(page)
  await page.click('button', 'Test this core')
  await page.see('It loaded in the sandbox')
  await page.click('button', 'Cancel', { within: ['dialog', 'Add a custom core'] })
  assert.deepEqual((await page.called('cancelCustomStaged')).path, { token: 'tok1' })
  assert.equal(count(page, 'approveCustomStaged'), 0)
})

scenario('a core from a web address is asked for with the password and its checksum', open(on(), stageRoutes({
  stageCustomUrl: () => problem(422, 'PLAY422', 'This isn’t the file you expected.'),
})), async (page) => {
  await page.click('button', 'Add a core')
  await page.click('tab', 'Web address')
  await page.type('textbox', /^Web address/, 'https://example.org/testcore.zip')
  await page.type('textbox', /^SHA-256 it should have/, OLD)
  await password(page)
  await page.click('button', 'Test this core')
  const c = await page.called('stageCustomUrl')
  assert.deepEqual(c.body, { password: PASSWORD, url: 'https://example.org/testcore.zip', sha256: OLD })
  await page.see('That core wasn’t added. This isn’t the file you expected.')
})

scenario('a core waiting in the cores folder is picked, and a refused one cannot be', open(on({
  placed: [{ key: 'ours/a', name: 'testcore_libretro.so', folder: '/data/cores', ours: true, size: 2048 }, { key: 'ours/b', name: 'broken.so', folder: '/data/cores', ours: true, size: 10, refuse: 'It is not a core.' }],
}), stageRoutes({ stageCustomPlaced: { token: 'tok2', report: report(), replaces: '' } })), async (page) => {
  await page.click('button', 'Add a core')
  await page.click('tab', 'In the cores folder')
  await page.see('It is not a core.')
  assert.equal((await page.find('radio', /broken\.so/)).disabled, true)
  await page.click('radio', /testcore_libretro\.so/)
  await password(page)
  await page.click('button', 'Test this core')
  assert.deepEqual((await page.called('stageCustomPlaced')).body, { password: PASSWORD, key: 'ours/a' })
  await page.see('It loaded in the sandbox')
  await page.click('button', 'Cancel', { within: ['dialog', 'Add a custom core'] })
})

scenario('a core that is here says how it has done, and its licence and consoles can be changed', open(on({ cores: [core({ defaultFor: ['nes'] })] }), {
  putCustomCore: core(),
}), async (page) => {
  await page.see('Third-party, unverified')
  await page.see('MIT, according to its info file')
  await page.see('Test console A (default)')
  await page.see('Started 3 times, 2.0 hours played, 1 ended in a failure.')
  await page.click('button', 'Consoles and notes')
  await page.click('checkbox', /^Test console B/)
  await page.type('textbox', /^Your notes/, 'Runs well.')
  await page.click('button', 'Save')
  const c = await page.called('putCustomCore')
  assert.deepEqual([c.path, c.body], [{ id: 'testcore-custom' }, { consoles: ['nes', 'gb'], defaultFor: ['nes'], license: '', note: 'Runs well.' }])
})

scenario('going back to an earlier version takes the password', open(on({
  cores: [core({ versions: [{ sha256: SHA, version: '1.2', addedAt: 1_700_000_000, current: true }, { sha256: OLD, version: '1.1', addedAt: 1_690_000_000, current: false }] })],
}), { rollbackCustomCore: core() }), async (page) => {
  await page.until('the details', () => page.eval("document.querySelector('.custom-core details').open = true"))
  await page.click('button', 'Go back to this')
  await page.see('Go back to this version?')
  await page.see('goes back to 1.1.')
  await password(page)
  await page.click('button', 'Test and go back')
  const c = await page.called('rollbackCustomCore')
  assert.deepEqual([c.path, c.body], [{ id: 'testcore-custom' }, { password: PASSWORD, sha256: OLD }])
  assert.equal((await page.askedFor('notify')).text, 'Back on that version')
})

scenario('a changed file does not run until it is approved again with the password', open(on({
  cores: [core({ state: { state: 'changed', found: OLD } })],
}), { reapproveCustomCore: core() }), async (page) => {
  await page.see('This core’s file has changed since you approved it')
  await page.see(`Found: ${OLD}`)
  await page.click('button', 'Test and approve again')
  await page.see('Only do this if you changed this file yourself.')
  await password(page)
  await page.click('button', 'Test and approve')
  const c = await page.called('reapproveCustomCore')
  assert.deepEqual([c.path, c.body], [{ id: 'testcore-custom' }, { password: PASSWORD }])
  assert.equal((await page.askedFor('notify')).text, 'Tested and approved')
})

scenario('files are added to a core with the password', open(on({ cores: [core()] }), {
  addCustomCoreFiles: { core: core(), added: ['testcore.info'], kept: ['testbios/x.bin'] },
}), async (page) => {
  await page.chooseFile('input[aria-label="Add files to Test custom core"]', 'testcore.info', 'corename = "Test"')
  await page.see('Add testcore.info?')
  await password(page)
  await page.click('button', 'Add', { within: ['dialog', 'Add testcore.info?'] })
  const c = await page.called('addCustomCoreFiles')
  assert.deepEqual([c.path, c.query], [{ id: 'testcore-custom' }, { password: PASSWORD, name: 'testcore.info' }])
  assert.equal(c.body.file.text, 'corename = "Test"')
  assert.equal((await page.askedFor('notify')).text, 'Added. 1 already in the BIOS folder and left alone.')
})

scenario('removing a core says saves stay, and a playing one cannot go', open(on({ cores: [core({ running: 1 })] })), async (page) => {
  await page.click('button', 'Remove')
  await page.see('Nobody’s saves are touched')
  await page.see('A game is playing with this core. Stop it first.')
  assert.equal((await page.find('button', 'Remove it')).disabled, true)
  await page.click('button', 'Cancel', { within: ['dialog', 'Remove Test custom core'] })
  assert.equal(count(page, 'deleteCustomCore'), 0)
})

scenario('a core is removed', open(on({ cores: [core()] }), { deleteCustomCore: { ok: true } }), async (page) => {
  await page.click('button', 'Remove')
  await page.click('button', 'Remove it')
  assert.deepEqual((await page.called('deleteCustomCore')).path, { id: 'testcore-custom' })
  assert.equal((await page.askedFor('notify')).text, 'Test custom core removed. Saves are untouched.')
})

scenario('what happened is listed from the server’s audit rows', open(on({
  audit: [{ time: '2026-12-01T10:00:00Z', action: 'added', target: 'testcore-custom', detail: 'Test custom core 1.2', person: 1 }, { time: '2026-12-01T09:00:00Z', action: 'turned-on', target: '', detail: '' }],
})), async (page) => {
  await page.until('the history', () => page.eval("document.querySelector('.custom-audit') && (document.querySelector('.custom-audit').open = true)"))
  const words = await page.eval("document.querySelector('.custom-audit').innerText")
  assert.match(words, /What’s happened \(2\)/)
  assert.match(words, /2026[\s\S]*Added testcore-custom by account 1[\s\S]*Test custom core 1\.2/)
  assert.match(words, /Custom cores turned on/)
})

scenario('a custom console is added from the form', open(on(), { createCustomConsole: console_ }), async (page) => {
  await page.click('button', 'Add a console')
  await page.type('textbox', /^Name$/, 'Test box')
  await page.type('textbox', /^Short name/, 'TB')
  await page.type('textbox', /^File extensions/, '.tb, .tb2')
  await page.type('textbox', /^BIOS file names/, 'tb.bin (required)\nextra.bin')
  await page.choose(/^Controller/, 'Like Test console A')
  await page.click('button', 'Add console')
  assert.deepEqual((await page.called('createCustomConsole')).body, {
    name: 'Test box', short: 'TB', extensions: ['.tb', '.tb2'], aliases: [], padLike: 'nes', cores: [],
    bios: [{ file: 'tb.bin', for: 'BIOS for this console', required: true }, { file: 'extra.bin', for: 'BIOS for this console', required: false }],
  })
  assert.equal((await page.askedFor('notify')).text, 'Test box added')
})

scenario('a custom console is edited and removed, asking first when it has games', open(on({ consoles: [console_] }), {
  putCustomConsole: console_, deleteCustomConsole: { ok: true },
}), async (page) => {
  await page.see('.tb, 2 games')
  await page.click('button', 'Edit Test box')
  await page.type('textbox', /^Short name/, 'TB2')
  await page.click('button', 'Save')
  const c = await page.called('putCustomConsole')
  assert.deepEqual([c.path, c.body.short, c.body.name], [{ id: 'custom-test' }, 'TB2', 'Test box'])
  await page.click('button', 'Remove Test box')
  await page.see('2 games are sorted under it.')
  await page.click('button', 'Cancel', { within: ['alertdialog', 'Remove Test box?'] })
  await page.none('alertdialog', 'Remove Test box?')
  assert.equal(count(page, 'deleteCustomConsole'), 0)
  await page.click('button', 'Remove Test box')
  await page.click('button', 'Remove', { within: ['alertdialog', 'Remove Test box?'] })
  assert.deepEqual((await page.called('deleteCustomConsole')).path, { id: 'custom-test' })
})
