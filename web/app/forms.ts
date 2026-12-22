// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A view's frame may not submit forms (its sandbox has no allow-forms): the browser drops the submission before a
// `submit` event is ever fired, so no <form onSubmit> would run. This raises the event itself when a form's submit button
// is pressed (which Enter in a field does too), after the browser's own checks of the fields; and on Enter in a field of a
// form that has no submit button.

export function formsInAView(doc: Document = document) {
  // On the way down: a form that stops the click from going further up (a dialog's backdrop closes on it) still submits.
  doc.addEventListener('click', (e) => {
    const button = (e.target as Element | null)?.closest?.('button, input[type=submit]') as HTMLButtonElement | null
    const form = button?.form
    if (!button || !form || button.type !== 'submit' || button.disabled || e.defaultPrevented) return
    e.preventDefault()
    if (!form.noValidate && !button.formNoValidate && !form.reportValidity()) return
    form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: button }))
  }, true)
  doc.addEventListener('keydown', (e) => {
    const field = e.target
    if (e.key !== 'Enter' || e.defaultPrevented || e.isComposing || !(field instanceof HTMLInputElement) || !field.form) return
    // With a submit button the browser clicks it for Enter, which is heard above.
    if ([...field.form.elements].some((el) => (el instanceof HTMLButtonElement || el instanceof HTMLInputElement) && el.type === 'submit')) return
    e.preventDefault()
    if (!field.form.noValidate && !field.form.reportValidity()) return
    field.form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }))
  })
}
