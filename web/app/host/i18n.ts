// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// English only: a view has no translation catalogue. The names stay (t, tx, tk, tn, num) so the shared parts read as they did;
// t fills {name} placeholders, the others hand their words back.
type Vars = Record<string, string | number>
export const t = (s: string, vars?: Vars) => (vars ? s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : s)
export const tx = (s: string) => s
export const tk = (s: string) => s
export const tn = (one: string, many: string, count: number) => t(count === 1 ? one : many, { count })
export const num = (n: number, o?: Intl.NumberFormatOptions) => new Intl.NumberFormat(undefined, o).format(n)
export const bidi = (s: string) => s
