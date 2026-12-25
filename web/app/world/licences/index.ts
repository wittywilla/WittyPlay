// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The full texts of the licences the players come under, so they can be read before accepting, offline.
import agpl3 from './agpl3.txt'
import gpl2 from './gpl2.txt'
import gpl3 from './gpl3.txt'
import lgpl21 from './lgpl21.txt'
import mame from './mame.txt'
import mpl2 from './mpl2.txt'
import playBsd2 from './play-bsd2.txt'

const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the “Software”), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`
const ZLIB = `This software is provided ‘as-is’, without any express or implied warranty. In no event will the authors be held liable for any damages arising from the use of this software.

Permission is granted to anyone to use this software for any purpose, including commercial applications, and to alter it and redistribute it freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not claim that you wrote the original software. If you use this software in a product, an acknowledgment in the product documentation would be appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be misrepresented as being the original software.
3. This notice may not be removed or altered from any source distribution.`

/** The text of a licence by its short name; empty for one a player wrote itself. */
export function licenceText(name: string): string {
  if (/AGPL/i.test(name)) return agpl3
  if (/LGPL/i.test(name)) return lgpl21
  if (/GPL-?v?3/i.test(name)) return gpl3
  const gpl = /GPL/i.test(name) ? gpl2 : ''
  const more = /MAME/.test(name) ? mame : /zlib/i.test(name) ? ZLIB : /\bMIT\b/.test(name) ? MIT : ''
  if (/MPL/i.test(name)) return mpl2
  if (/BSD-2/i.test(name)) return playBsd2
  return [gpl, more].filter(Boolean).join('\n\n———\n\n')
}
