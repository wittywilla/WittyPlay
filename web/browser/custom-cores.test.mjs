// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The custom-cores view: what changes a core's program. The app asks for the password; the view never does, and says so when a
// refusal shows it wasn't given.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { LIBRARIES } from './fixtures/common.mjs'
import { everyView } from './fixtures/views.mjs'

const SHA = 'a'.repeat(64)
const CORE = { id: 'custom_test', name: 'Test core', versions: [{ sha256: SHA, version: '1.0', addedAt: 1, current: false }] }
const status = (more = {}) => ({ ...everyView('custom-cores').routes.getCustomCores, enabled: true, cores: [CORE], ...more })
const world = (params, more = {}, said = status()) => ({ view: 'custom-cores', params, routes: { getCustomCores: said, listGameLibraries: LIBRARIES, ...more } })
const REFUSED = problem(403, 'confirm-password', 'This takes your password.')

scenario('turning them on sends no password, and goes to the list', () => world({ of: 'on' }, { putCustomEnabled: { enabled: true } }, status({ enabled: false })), async (page) => {
  await page.click('button', 'Turn them on')
  assert.deepEqual((await page.called('putCustomEnabled')).body, { enabled: true })
  assert.deepEqual(await page.askedFor('navigate'), { page: 'wittyplay-custom' })
  assert.equal(await page.eval("document.querySelectorAll('input[type=password]').length"), 0)
})

scenario('without the password nothing changes, and it says so', () => world({ of: 'on' }, { putCustomEnabled: REFUSED }, status({ enabled: false })), async (page) => {
  await page.click('button', 'Turn them on')
  await page.see('Nothing was changed.')
  assert.equal(page.asked.filter((a) => a.method === 'navigate').length, 0)
  page.session.errors.length = 0
})

scenario('a machine that has not allowed them offers no way to turn them on', () => world({ of: 'on' }, {}, status({ enabled: false, canEnable: false })), async (page) => {
  await page.see('Turn on custom cores')
  assert.equal(await page.eval("document.querySelector('button[type=submit]').disabled"), true)
})

scenario('a core from an address is tested, then shown for approval', () => world({ of: 'address' }, { stageCustomUrl: { token: 't-1', report: { name: 'New core' } } }), async (page) => {
  await page.type('textbox', 'Its address', 'https://example.test/core.zip')
  await page.click('button', 'Test this core')
  assert.deepEqual((await page.called('stageCustomUrl')).body, { url: 'https://example.test/core.zip', sha256: '', replaces: '' })
  assert.deepEqual(await page.askedFor('navigate'), { page: 'wittyplay-custom-approve', params: { item: 't-1', name: 'New core' } })
})

scenario('going back names the version and nothing else', () => world({ of: `rollback~${SHA}`, item: CORE.id }, { rollbackCustomCore: { ok: true } }), async (page) => {
  await page.click('button', 'Test and go back')
  const call = await page.called('rollbackCustomCore')
  assert.deepEqual([call.path, call.body], [{ id: CORE.id }, { sha256: SHA }])
})

scenario('a core that has gone says so', () => world({ of: 'reapprove', item: 'custom_gone' }), async (page) => {
  await page.see('That core isn’t here any more.')
})
