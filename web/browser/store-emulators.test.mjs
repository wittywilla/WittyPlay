// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Standalone emulators (PLAY-628): where they run, their settings, installing with the licence shown, updating,
// cancelling and removing, BIOS files, running games, programs of one's own and emulators added by hand (PLAY-645).
import assert from 'node:assert/strict'
import { problem, reply, scenario } from './driver.mjs'
import { dockerStatus, emulator, emulatorRoutes, gamingRoutes, INSTALLED, job, session } from './fixtures/store.mjs'

const open = (routes = {}, more = {}) => () => ({ view: 'store', params: { section: 'emulators' }, routes: { ...gamingRoutes(), ...emulatorRoutes(), ...routes }, ...more })
const count = (page, op) => page.calls.filter((c) => c.op === op).length
const card = (page, name = 'Test emulator') => page.until(`the card of ${name}`, () => page.eval(`document.querySelector('article[aria-label="${name}"]')?.innerText || ''`))

scenario('it says where emulators run, whether Docker or the local sandbox can, and what that reaches', open(), async (page) => {
  await page.see('A Docker container')
  await page.see('API 1.47 · linux amd64 · runs as root')
  await page.see('unix:///var/run/docker.sock')
  await page.see('8 processor threads · 16 GB of memory')
  await page.see('Worth a look. None for containers.')
  await page.see('Access to Docker is the same as root on this computer')
  await page.see('Nothing is running.')
})

scenario('rootless Docker says so, and the local sandbox hides what only containers use', open({
  getDockerStatus: dockerStatus({ rootless: true, runtime: 'local' }),
  getDockerSettings: { settings: { 'docker.enabled': true, 'docker.runtime': 'local' }, schema: [{ key: 'docker.enabled', kind: 'toggle', label: 'Standalone emulators', default: false, scope: 'admin' }, { key: 'docker.network', kind: 'toggle', label: 'Containers may use the network', default: false, scope: 'admin' }], backends: ['local'] },
}), async (page) => {
  await page.see('rootless')
  await page.see('The local sandbox, without Docker')
  await page.settled()
  await page.none('switch', 'Containers may use the network')
  await page.gone('Access to Docker is the same as root')
})

scenario('the settings are saved whole, and Discard puts them back', open({ putDockerSettings: ({ body }) => body }), async (page) => {
  await page.type('spinbutton', 'Games at once', '3')
  await page.click('button', 'Discard')
  await page.settled()
  assert.equal(count(page, 'putDockerSettings'), 0)
  await page.choose('Where they run', 'In the local sandbox')
  await page.type('spinbutton', 'Games at once', '3')
  await page.click('switch', 'Standalone emulators')
  await page.click('button', /^Save/)
  assert.deepEqual((await page.called('putDockerSettings')).body, { 'docker.enabled': false, 'docker.runtime': 'local', 'docker.network': false, 'docker.maxContainers': 3, 'docker.memoryMB': 4096 })
  assert.equal((await page.askedFor('notify')).text, 'Settings saved')
  await page.called('getDockerStatus', { nth: 1 })
})

scenario('a card gives the licence, what it needs, the download and its BIOS files', open(), async (page) => {
  const words = await card(page)
  assert.match(words, /Version 2\.0 · [\s\S]*Not installed[\s\S]*Needs a BIOS file[\s\S]*Licence: GPL-3\.0[\s\S]*Needs 4 GB of memory, 4 processor cores and a graphics card[\s\S]*Download: 52 MB/)
  assert.match(words, /testbios\/emu\.bin\s*Not found yet\. Needed to start\./)
})

scenario('installing asks after the licence is shown, sends that licence, shows progress and can be cancelled', open({
  installDockerEmulator: job(), getDockerEmulatorInstall: job('running', { got: 39_000_000 }), cancelDockerEmulatorInstall: reply(204),
  listDockerEmulators: ({ n }) => (n > 2 ? [emulator({ job: job('cancelled') })] : [emulator()]),
}), async (page) => {
  await page.click('button', 'Install Test emulator')
  await page.see('Install Test emulator?')
  await page.see('No games and no BIOS files come with it.')
  await page.click('button', 'Cancel', { within: ['dialog', 'Install Test emulator?'] })
  assert.equal(count(page, 'installDockerEmulator'), 0, 'nothing without the licence being accepted')
  await page.click('button', 'Install Test emulator')
  await page.click('button', 'Install', { within: ['dialog', 'Install Test emulator?'] })
  const c = await page.called('installDockerEmulator')
  assert.deepEqual([c.path, c.body], [{ id: 'testemu' }, { license: 'GPL-3.0' }])
  await page.see('Downloading · 26 MB of 52 MB')
  await page.called('getDockerEmulatorInstall')
  await page.see('Downloading · 39 MB of 52 MB')
  await page.click('button', 'Cancel installing Test emulator')
  assert.deepEqual((await page.called('cancelDockerEmulatorInstall')).path, { id: 'testemu' })
  await page.see('The install was cancelled.')
})

scenario('an update is offered with the licence again, and installed emulators have Settings and Remove', open({
  listDockerEmulators: ({ n }) => (n > 2 ? [emulator()] : [emulator({ installed: INSTALLED, updateAvailable: true, runnable: true })]),
  installDockerEmulator: job('done', { phase: 'done' }), uninstallDockerEmulator: reply(204),
}), async (page) => {
  await page.see('Update available')
  await page.see('Installed: version 1.9')
  await page.click('button', 'Update Test emulator')
  await page.click('button', 'Update', { within: ['dialog', 'Update Test emulator?'] })
  assert.deepEqual((await page.called('installDockerEmulator')).body, { license: 'GPL-3.0' })
  await page.click('button', 'Remove Test emulator')
  await page.see('Your games, saves and BIOS files stay where they are')
  await page.click('button', 'Cancel', { within: ['alertdialog', 'Remove Test emulator?'] })
  assert.equal(count(page, 'uninstallDockerEmulator'), 0)
  await page.click('button', 'Remove Test emulator')
  await page.click('button', 'Remove', { within: ['alertdialog', 'Remove Test emulator?'] })
  assert.deepEqual((await page.called('uninstallDockerEmulator')).path, { id: 'testemu' })
  assert.equal((await page.askedFor('notify')).text, 'Test emulator removed')
})

scenario('an install that the server refuses says why on the card', open({
  installDockerEmulator: () => problem(409, 'license', 'The licence has changed. Look again before installing.'),
}), async (page) => {
  await page.click('button', 'Install Test emulator')
  await page.click('button', 'Install', { within: ['dialog', 'Install Test emulator?'] })
  await page.see('The licence has changed. Look again before installing.')
})

scenario('one that cannot be installed or run says why', open({
  listDockerEmulators: [emulator({ installable: false, why: 'No build for this computer.', installed: INSTALLED, runnable: false, whyNot: 'No graphics card for containers.' })],
}), async (page) => {
  await page.see('Installed, can’t run yet')
  await page.see('No build for this computer.')
  await page.see('No graphics card for containers.')
  await page.none('button', 'Install Test emulator')
})

scenario('a running game is shown with whose it is, and can be stopped after asking', open({
  listDockerSessions: ({ n }) => (n > 1 ? [] : [session()]), stopDockerSession: reply(204),
}), async (page) => {
  await page.see('Sam · Test emulator · docker')
  await page.see('1 device watching')
  await page.click('button', 'Stop Test game')
  await page.see('This ends Sam’s game in Test emulator.')
  await page.click('button', 'Stop the game', { within: ['alertdialog', 'Stop Test game?'] })
  assert.deepEqual((await page.called('stopDockerSession')).path, { sid: 's1' })
  assert.equal((await page.askedFor('notify')).text, 'Stopped')
  await page.see('Nothing is running.')
})

scenario('a program of your own is added as a list, changed and removed', open({
  putDockerOwn: ({ body }) => ({ own: body.map((p, i) => ({ id: `own-${i}`, ...p })), max: 32 }),
}), async (page) => {
  await page.click('button', 'Add a program')
  assert.equal((await page.find('button', 'Save', { within: ['dialog', 'Add your own emulator program'] })).disabled, true)
  await page.type('textbox', 'Name', 'My emulator')
  await page.type('textbox', 'The program’s full path', '/opt/testemu/run')
  await page.type('textbox', 'Its command line', '--full "{game}"')
  await page.click('switch', 'Test console A')
  await page.click('button', 'Save', { within: ['dialog', 'Add your own emulator program'] })
  assert.deepEqual((await page.called('putDockerOwn')).body, [{ name: 'My emulator', systems: ['nes'], program: '/opt/testemu/run', args: ['--full', '{game}'] }])
  await page.click('button', 'Change')
  await page.type('textbox', 'Name', 'My other emulator')
  await page.click('button', 'Save', { within: ['dialog', 'Change My emulator'] })
  assert.equal((await page.called('putDockerOwn', { nth: 1 })).body[0].name, 'My other emulator')
  await page.click('button', 'Remove')
  await page.click('button', 'Remove', { within: ['alertdialog', 'Remove My other emulator?'] })
  assert.deepEqual((await page.called('putDockerOwn', { nth: 2 })).body, [])
  await page.see('None yet.')
})

// Added by hand: an emulator that is never downloaded.
const manual = (more = {}) => ({ download: 'https://example.org/manual', programs: ['testemu'], system: 'linux', dropFolder: '/config/emulators', file: 'emulators.json', ...more })
const byHand = emulator({ manual: { download: 'https://example.org/manual' }, installable: false, bios: [] })

scenario('an emulator is added by its program’s path, and a wrong one says so', open({
  listDockerEmulators: [byHand], getDockerEmulatorManual: manual(),
  addDockerEmulatorManual: ({ body, n }) => (n === 1 ? problem(400, 'not-it', `${body.program} isn’t Test emulator.`) : manual({ installed: { id: 'testemu', version: '3.1', source: 'manual', installedAt: 1_700_000_000 } })),
}), async (page) => {
  await page.see('Never downloaded')
  await page.click('button', 'Add Test emulator you installed yourself')
  await page.see('Nothing was found where it’s usually installed or in /config/emulators.')
  assert.equal((await page.find('button', 'Add', { within: ['dialog', 'Add Test emulator you installed yourself'] })).disabled, true)
  await page.type('textbox', /Or its program, by its full path/, '/opt/wrong')
  await page.click('button', 'Add', { within: ['dialog', 'Add Test emulator you installed yourself'] })
  assert.deepEqual((await page.called('addDockerEmulatorManual')).body, { program: '/opt/wrong' })
  await page.see('/opt/wrong isn’t Test emulator.')
  await page.type('textbox', /Or its program, by its full path/, '/opt/testemu/run')
  await page.click('button', 'Add', { within: ['dialog', 'Add Test emulator you installed yourself'] })
  assert.deepEqual((await page.called('addDockerEmulatorManual', { nth: 1 })).body, { program: '/opt/testemu/run' })
  assert.equal((await page.askedFor('notify')).text, 'Test emulator 3.1 added')
  await page.none('dialog', 'Add Test emulator you installed yourself')
})

scenario('one that is found is added without a path, and Cancel adds nothing', open({
  listDockerEmulators: [byHand], getDockerEmulatorManual: manual({ detected: { program: '/usr/bin/testemu', dir: '/usr/bin', entry: 'testemu', version: '3.0' } }),
  addDockerEmulatorManual: manual(),
}), async (page) => {
  await page.click('button', 'Add Test emulator you installed yourself')
  await page.see('Found: /usr/bin/testemu, version 3.0.')
  await page.click('button', 'Cancel', { within: ['dialog', 'Add Test emulator you installed yourself'] })
  assert.equal(count(page, 'addDockerEmulatorManual'), 0)
  await page.click('button', 'Add Test emulator you installed yourself')
  await page.click('button', 'Add', { within: ['dialog', 'Add Test emulator you installed yourself'] })
  assert.deepEqual((await page.called('addDockerEmulatorManual')).body, { program: '' })
})

scenario('someone who is not an administrator is not offered emulators', open({}, { admin: false }), async (page) => {
  await page.see('What this server plays')
  await page.settled()
  assert.equal(count(page, 'getDockerStatus') + count(page, 'listDockerEmulators') + count(page, 'listDockerSessions'), 0)
})
