// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The performance profile (PLAY-632): the suggestion and why, what each profile suits, and choosing one.
import assert from 'node:assert/strict'
import { problem, scenario } from './driver.mjs'
import { gamingRoutes, profilesView } from './fixtures/store.mjs'

const open = (routes = {}, more = {}) => () => ({ view: 'store', params: { section: 'performance' }, routes: { ...gamingRoutes(), ...routes }, ...more })
const options = (page) => page.eval("[...document.querySelector('.wplay-perf select').options].map((o) => o.text)")

scenario('the suggestion says why, the profile in use is the chosen one, and each says what it suits', open({ listPerformanceProfiles: profilesView('', 'light') }), async (page) => {
  await page.see('How strong this server is: the standard every emulator starts with.')
  await page.see('Suggested for this server: Light. 4 processor threads.')
  assert.equal((await page.find('combobox', /^Performance profile/)).value, 'Balanced: six cores')
  assert.deepEqual(await options(page), ['Very light: small computers', 'Light (suggested): four cores', 'Balanced: six cores', 'High quality: eight cores'])
  await page.see('Such as Test machine balanced. What Balanced does.')
  assert.equal(page.calls.filter((c) => c.op === 'putPerformanceProfile').length, 0, 'looking changes nothing')
})

for (const [id, label] of [['lightest', 'Very light'], ['light', 'Light'], ['high', 'High quality']]) {
  scenario(`choosing ${label} saves it and says so`, open({ putPerformanceProfile: ({ path }) => profilesView(path.id) }), async (page) => {
    await page.choose(/^Performance profile/, (await page.until('the options', async () => (await options(page)).find((o) => o.startsWith(label)))))
    const c = await page.called('putPerformanceProfile')
    assert.deepEqual([c.path, c.body], [{ id }, {}])
    await page.see(`${label} is what every emulator starts with now.`)
    await page.see(`Such as Test machine ${id}.`)
  })
}

scenario('going back to Balanced from a chosen profile saves that too', open({
  listPerformanceProfiles: profilesView('high'), putPerformanceProfile: ({ path }) => profilesView(path.id),
}), async (page) => {
  await page.choose(/^Performance profile/, 'Balanced: six cores')
  assert.deepEqual((await page.called('putPerformanceProfile')).path, { id: 'balanced' })
})

scenario('a refusal is said on the page', open({ putPerformanceProfile: () => problem(500, 'PLAY500', 'the profile could not be kept') }), async (page) => {
  await page.choose(/^Performance profile/, 'Very light: small computers')
  await page.see('the profile could not be kept')
})

scenario('My game settings, for one console, opens in the app', open(), async (page) => {
  await page.click('link', 'My game settings')
  assert.deepEqual(await page.askedFor('navigate'), { view: 'preferences' })
})

scenario('someone who is not an administrator sees no profile and nothing is asked', open({}, { admin: false }), async (page) => {
  await page.see('What this server plays')
  await page.gone('How strong is this server?')
  await page.settled()
  assert.equal(page.calls.filter((c) => c.op === 'listPerformanceProfiles').length, 0)
})
