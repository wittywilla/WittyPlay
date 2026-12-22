// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the signed-in profile may do. A view isn't told (the host enforces it on every call it makes), so nothing is limited
// here: useMyLimits answers null, and featureOff says "on".
export type MyLimits = { limited: boolean; kind: string; features: Record<string, boolean> }
export const useMyLimits = (): MyLimits | null => null
export const featureOff = (l: Pick<MyLimits, 'features'> | null | undefined, feature: string) => !!l && l.features?.[feature] === false
