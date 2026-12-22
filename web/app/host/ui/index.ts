// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The shared parts, as the old pages import them (the server's ui/index, kept to what a view uses).
export { Button, IconButton, LinkButton, btnClass, type ButtonSize, type ButtonVariant } from './Button'
export { Tooltip } from './Tooltip'
export { Field, Input, Select, Switch, Textarea } from './Field'
export { Chip, Chips, Segmented, Tabs, type Option, type TabItem } from './Choice'
export { AskHost, Dialog, Sheet, ask, useBackCloses } from './Overlay'
export { Menu, type MenuEntry } from './Menu'
export { ToastHost, type ToastOptions } from './Toast'
export { toast } from '../state'
export { RowSheet, Rows, SheetRow } from './RowSheet'
export { Card, CardRow, EmptyState, LoadError, Notice, PageSkeleton, PosterCard, Progress, ProgressRing, Shelf, Skeleton, SkeletonGrid, Spinner, shapeFor, type PageShape, type PosterShape } from './Surface'
export { useUserPref, setUserPref, getUserPref } from './userPrefs'
