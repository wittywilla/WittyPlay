// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Writes web/app/operations.ts from api.json: every route the module documents, as [method, path, operationId].
// The pages call routes by their old paths (api.get('/modules/wittyplay/games/12/saves')) and web/app/api.ts finds
// the operationId in this table, so the table must match api.json (scripts/test-web.mjs checks it).
//
//   npm run ops
import { readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))

/** The rows of the table, from the parsed api.json. */
export function rows(api) {
  const out = []
  for (const [path, item] of Object.entries(api.paths)) {
    for (const [method, op] of Object.entries(item)) {
      if (op && typeof op === 'object' && op.operationId) out.push([method.toUpperCase(), path, op.operationId])
    }
  }
  return out
}

export function render(api) {
  const lines = rows(api).map((r) => `  ${JSON.stringify(r)},`)
  return `// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Generated from api.json by scripts/gen-ops.mjs (npm run ops). Do not edit by hand.
export const OPERATIONS: readonly (readonly [method: string, path: string, operationId: string])[] = [
${lines.join('\n')}
]
`
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const api = JSON.parse(readFileSync(join(root, 'api.json'), 'utf8'))
  writeFileSync(join(root, 'web/app/operations.ts'), render(api))
  console.log(`web/app/operations.ts: ${rows(api).length} operations`)
}
