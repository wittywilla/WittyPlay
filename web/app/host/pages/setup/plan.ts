// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What a setup step is told about itself and about the server. The wizard that runs the steps stays in the app; WittyPlay's own
// Games step is drawn by a view and gets these shapes.
export type StepInfo = { id: string; title?: string; later?: { where: string }; [k: string]: unknown }
export type Facts = Record<string, unknown>

/** The games promise, in one place: setup's Games step and the games folder panel both say it. */
export const GAMES_LINE = 'Point it at your games folder and leave it. Anything it can’t prove is listed for you to look at.'
