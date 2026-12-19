// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { host } from '../bridge'

/** Offers a text as a file to save (witty.save: the host asks the person where to put it). */
export async function saveText(name: string, type: string, text: string): Promise<boolean> {
  const r = await host().save(name, type, text)
  return !!(r as { saved?: boolean } | undefined)?.saved
}
