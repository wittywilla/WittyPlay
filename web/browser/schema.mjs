// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Checks what goes over the made-up host against the schemas api.json declares, so a fixture (or a page's
// request) can't drift from the contract. Only the keywords api.json uses are known; another one is an error.
import { readFileSync } from 'node:fs'

const api = JSON.parse(readFileSync(new URL('../../api.json', import.meta.url), 'utf8'))
const source = readFileSync(new URL('../app/api.ts', import.meta.url), 'utf8')
/** The operations the pages call that api.json doesn't document yet (web/app/api.ts PENDING). */
const pending = new Set([...source.matchAll(/\['(?:GET|PUT|POST|PATCH|DELETE)', '[^']+', '(\w+)'\]/g)].map((m) => m[1]))

const operations = new Map()
for (const methods of Object.values(api.paths)) {
  for (const o of Object.values(methods)) if (o?.operationId) operations.set(o.operationId, o)
}

const KNOWN = new Set(['type', 'properties', 'required', 'additionalProperties', 'items', 'enum', '$ref', 'description'])

/** What is wrong with `value` under `schema`, as a list of sentences. */
export function problems(schema, value, at = '$') {
  if (!schema) return []
  if (schema.$ref) return problems(api.components.schemas[schema.$ref.split('/').pop()], value, at)
  const unknown = Object.keys(schema).find((k) => !KNOWN.has(k))
  if (unknown) return [`${at}: the checker does not know the keyword ${unknown}`]
  if (schema.enum && !schema.enum.includes(value)) return [`${at}: ${JSON.stringify(value)} is not one of ${schema.enum}`]
  const is = value === null ? 'null' : Array.isArray(value) ? 'array' : Number.isInteger(value) ? 'integer' : typeof value
  if (schema.type && schema.type !== is && !(schema.type === 'number' && is === 'integer')) return [`${at}: ${is} where api.json says ${schema.type}`]
  const out = []
  if (is === 'array') value.forEach((v, i) => out.push(...problems(schema.items, v, `${at}[${i}]`)))
  if (is === 'object') {
    for (const k of schema.required ?? []) if (value[k] === undefined) out.push(`${at}.${k}: required by api.json and missing`)
    for (const [k, v] of Object.entries(value)) {
      if (v === undefined) continue
      const own = schema.properties?.[k]
      if (own) out.push(...problems(own, v, `${at}.${k}`))
      else if (schema.additionalProperties === false) out.push(`${at}.${k}: api.json allows no such field`)
      else if (typeof schema.additionalProperties === 'object') out.push(...problems(schema.additionalProperties, v, `${at}.${k}`))
    }
  }
  return out
}

/** Whether a page may call this operation at all. */
export const known = (operation) => operations.has(operation) || pending.has(operation)

const json = (content) => content?.['application/json']?.schema

/** What is wrong with the body a page sent to an operation. A file (the body of an upload) is not JSON. */
export function requestProblems(operation, body) {
  const schema = json(operations.get(operation)?.requestBody?.content)
  if (!schema) return []
  if (body === undefined) return operations.get(operation).requestBody.required ? ['$: a body is required'] : []
  return problems(schema, body)
}

/** What is wrong with a fixture's answer to an operation. */
export function answerProblems(operation, status, body) {
  if (status >= 400) return problems(api.components.schemas.Problem, body)
  // "No content" has nothing to check: api.json gives only the 200 form, and several handlers answer 204.
  if (status === 204) return body === undefined || body === null ? [] : ['$: a 204 has no body']
  const responses = operations.get(operation)?.responses
  const code = responses && Object.keys(responses).find((c) => c.startsWith('2'))
  return problems(json(responses?.[code]?.content), body)
}
