// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Saving a file of the module's (a .wittyplay file, a save state, a battery save) from a view. A view's frame has no downloads and
// witty.save takes text only, so a text file (the .wittyplay files are JSON) goes to the host with saveModuleText, and a binary one
// (a save state, a battery save) is a gap: saveBinaryFile offers it as a download from a picture-style address, which does
// something only where the host's frame lets a download through.
import { api, binaryUrl, type Bytes } from '../api'
import { saveText } from '../host/download'

const NAME = /[\\/:*?"<>|\u0000-\u001f]/g

/** A name the host will take: no folder, none of the forbidden characters, 1 to 120 characters. */
export const fileName = (name: string) => (name.replace(NAME, '_').trim().slice(0, 120) || 'file')

/** Asks a route for a text file (its bytes are read as UTF-8) and offers it to the person to keep. Answers whether it was saved. */
export async function saveModuleText(path: string, name: string, type = 'application/json'): Promise<boolean> {
  const r = await api.get<Bytes | string | object>(path)
  let text: string
  if (typeof r === 'string') text = r
  else if (r && 'base64' in r) {
    const bin = atob(r.base64)
    text = new TextDecoder().decode(Uint8Array.from(bin, (c) => c.charCodeAt(0)))
  } else text = JSON.stringify(r, null, 2)
  return saveText(fileName(name), type, text)
}

/** Offers a binary file of one of the module's routes as a download. Answers false when it can't come. */
export async function saveBinaryFile(path: string, name: string): Promise<boolean> {
  try {
    const url = await binaryUrl(path, Date.now())
    const a = document.createElement('a')
    a.href = url
    a.download = fileName(name)
    a.rel = 'noopener'
    document.body.appendChild(a)
    a.click()
    a.remove()
    return true
  } catch {
    return false
  }
}
