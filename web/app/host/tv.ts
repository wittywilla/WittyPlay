// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]):not([type=hidden]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'

/**
 * For a page that has just arrived on a screen across the room, where a remote has nothing to see until something has the focus:
 * the first thing in the page's main part. False when the page is still arriving (a spinner shows) or something is open over it.
 */
export function focusFirst(): boolean {
  const main = document.getElementById('main') || document.getElementById('root')
  if (!main || document.querySelector('[role=dialog], [role=alertdialog], [role=menu]')) return false
  if (main.querySelector('.loading-box, .skeleton-grid')) return false
  const list = Array.from(main.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((el) => !el.hasAttribute('data-nav-skip') && !el.closest('.legal-note') && el.offsetParent !== null)
  const first = list[0]
  if (!first) return false
  first.focus({ preventScroll: true })
  return true
}
