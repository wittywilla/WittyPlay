// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Runs WittyPlay's browser tests, which feed simulated gamepads to the real code in
// plain Node: esbuild (a development dependency) puts each web/tests/*.test.ts together with what it
// imports (the player's own files and the local host kit), and Node's own test runner runs it.
import { spawnSync } from 'node:child_process'
import { readdirSync, realpathSync, rmSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'

const dir = realpathSync(fileURLToPath(new URL('../web/tests/', import.meta.url))) + '/'
let failed = false
for (const f of readdirSync(dir).filter((n) => n.endsWith('.test.ts'))) {
  const out = dir + f.replace(/\.ts$/, '.tmp.mjs') // beside the test, as it finds its data from there
  await build({
    entryPoints: [dir + f], outfile: out, bundle: true, format: 'esm', platform: 'node', logLevel: 'warning', jsx: 'automatic',
    loader: { '.txt': 'text', '.svg': 'dataurl', '.png': 'dataurl' },
  })
  const r = spawnSync(process.execPath, ['--test', '--test-timeout=30000', '--test-force-exit', out], { stdio: 'inherit' })
  rmSync(out, { force: true })
  rmSync(out.replace(/\.mjs$/, '.css'), { force: true }) // what esbuild writes for a screen that imports a stylesheet
  if (r.status !== 0) failed = true
}
// The tests of the files with no browser in them run straight from their source.
const mjs = readdirSync(fileURLToPath(new URL('../web/', import.meta.url))).filter((n) => n.endsWith('.test.mjs')).map((n) => `web/${n}`)
const r = spawnSync(process.execPath, ['--experimental-strip-types', '--no-warnings', '--test', ...mjs], { stdio: 'inherit', cwd: fileURLToPath(new URL('..', import.meta.url)) })
if (r.status !== 0) failed = true
process.exit(failed ? 1 : 0)
