// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The world's icons: rounded lines of one weight, drawn here.
import type { ReactNode } from 'react'
const I = ({ children, solid }: { children: ReactNode; solid?: boolean }) => <svg className="w-icon" viewBox="0 0 24 24" fill={solid ? 'currentColor' : 'none'} stroke={solid ? 'none' : 'currentColor'} strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">{children}</svg>
const D: Record<string, ReactNode> = {
  home: <path d="M4 11l8-7 8 7v8a1.5 1.5 0 01-1.5 1.5H15V15a1 1 0 00-1-1h-4a1 1 0 00-1 1v5.5H5.5A1.5 1.5 0 014 19z" />,
  consoles: <><path d="M7.5 8h9a5 5 0 015 5.4l-.3 2.6a2.8 2.8 0 01-5 1.4L15 16H9l-1.2 1.4a2.8 2.8 0 01-5-1.4l-.3-2.6A5 5 0 017.5 8z" /><path d="M8 11v3M6.5 12.5h3M15.5 11.5h.01M17.5 13.5h.01" /></>,
  games: <><rect x="4" y="4" width="6.5" height="6.5" rx="1.6" /><rect x="13.5" y="4" width="6.5" height="6.5" rx="1.6" /><rect x="4" y="13.5" width="6.5" height="6.5" rx="1.6" /><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.6" /></>,
  together: <><circle cx="9" cy="8.5" r="3.3" /><path d="M3 19c.3-3.3 2.7-5.2 6-5.2s5.7 1.9 6 5.2M15.5 5.6a3.2 3.2 0 010 5.8M18 14.3c1.8.7 2.8 2.3 3 4.7" /></>,
  memories: <><rect x="3.5" y="5" width="17" height="14" rx="2.6" /><path d="M4 16.5l4.5-4.5 4 4 2.5-2.5 5 4.5" /><circle cx="15.5" cy="9.5" r="1.2" /></>,
  search: <><circle cx="10.8" cy="10.8" r="6.3" /><path d="M15.6 15.6L20.5 20.5" /></>,
  settings: <path d="M4 7h9M17 7h3M4 17h3M11 17h9M15 4.8v4.4M9 14.8v4.4M4 12h16" />,
  sort: <path d="M4 7h16M7 12h10M10 17h4" />,
  undo: <path d="M5 5v5h5M5.6 14.5A7.5 7.5 0 107 7.3L5 10" />,
  tv: <><rect x="3.5" y="5" width="17" height="11.5" rx="2" /><path d="M8.5 20h7" /></>,
  back: <path d="M19 12H5.5M11 6l-6 6 6 6" />,
  exit: <path d="M14 4h4.5A1.5 1.5 0 0120 5.5v13a1.5 1.5 0 01-1.5 1.5H14M15 12H4M8 8l-4 4 4 4" />,
  next: <path d="M9 5.5l6.5 6.5L9 18.5" />, prev: <path d="M15 5.5L8.5 12l6.5 6.5" />,
  full: <path d="M4 9V5.5A1.5 1.5 0 015.5 4H9M15 4h3.5A1.5 1.5 0 0120 5.5V9M20 15v3.5a1.5 1.5 0 01-1.5 1.5H15M9 20H5.5A1.5 1.5 0 014 18.5V15" />,
  help: <><circle cx="12" cy="12" r="8.5" /><path d="M9.7 9.4a2.4 2.4 0 114 1.9c-1 .7-1.7 1.1-1.7 2.2M12 16.6h.01" /></>,
  look: <><path d="M12 3.5a8.5 8.5 0 100 17c1.6 0 2-1 1.5-2.1-.6-1.4.3-2.7 1.8-2.7h2.4a2.8 2.8 0 002.8-2.8C20.5 7.6 16.7 3.5 12 3.5z" /><path d="M7.8 12.5h.01M9.5 8.3h.01M14.3 8h.01" strokeWidth="2.8" /></>,
  heart: <path d="M12 20S4 15.3 4 9.4A4.3 4.3 0 0112 7.2a4.3 4.3 0 018 2.2C20 15.3 12 20 12 20z" />,
  more: <path d="M6 12h.01M12 12h.01M18 12h.01" strokeWidth="3.2" />,
  info: <><circle cx="12" cy="12" r="8.5" /><path d="M12 11.2v5M12 7.9h.01" /></>, warn: <><path d="M12 4l9 15.5H3z" /><path d="M12 10v4M12 16.7h.01" /></>,
  check: <path d="M5 12.5l4.5 4.5L19 7.5" />, close: <path d="M6 6l12 12M18 6L6 18" />, plus: <path d="M12 5v14M5 12h14" />, minus: <path d="M5 12h14" />,
  save: <><path d="M5.5 4H16l4 4v10.5a1.5 1.5 0 01-1.5 1.5h-13A1.5 1.5 0 014 18.5v-13A1.5 1.5 0 015.5 4z" /><path d="M8 4v4.5h6.5M8 20v-6h8v6" /></>,
  clock: <><circle cx="12" cy="12" r="8.5" /><path d="M12 7v5.2l3.3 2" /></>, trash: <path d="M5 7h14M9.5 7V4.5h5V7M7 7l.8 12.5h8.4L17 7M10.5 11v5M13.5 11v5" />,
  copy: <><rect x="8.5" y="8.5" width="11.5" height="11.5" rx="2" /><path d="M15.5 5.5v-.5A1.5 1.5 0 0014 3.5H5.5A1.5 1.5 0 004 5v8.5A1.5 1.5 0 005.5 15H6" /></>,
  code: <path d="M8.5 7L3.5 12l5 5M15.5 7l5 5-5 5" />, patch: <path d="M9 4.5l10.5 10.5a3.2 3.2 0 01-4.5 4.5L4.5 9A3.2 3.2 0 019 4.5zM10 10h.01M14 14h.01M12 12h.01" />,
  trophy: <path d="M8 4.5h8V10a4 4 0 01-8 0zM8 6H4.5v1.5A3.5 3.5 0 008 11M16 6h3.5v1.5A3.5 3.5 0 0116 11M12 14v3.5M8.5 20h7l-1-2.5h-5z" />,
  shield: <path d="M12 3.5l7 2.7v5.3c0 4.2-2.8 7.2-7 9-4.2-1.8-7-4.8-7-9V6.2z" />, chip: <><rect x="7" y="7" width="10" height="10" rx="2" /><path d="M10 7V4M14 7V4M10 20v-3M14 20v-3M7 10H4M7 14H4M20 10h-3M20 14h-3" /></>,
  key: <><circle cx="8" cy="15.5" r="3.8" /><path d="M10.8 12.7L19 4.5M15.5 8l2.7 2.7" /></>, download: <path d="M12 4v11M7.5 11l4.5 4.5 4.5-4.5M5 20h14" />, wave: <path d="M4 12h2.5l2-6 3.5 12 3-9 1.8 3H20" />, folder: <path d="M4 18V6.5A1.5 1.5 0 015.5 5h4L12 7.5h6.5A1.5 1.5 0 0120 9v9a1.5 1.5 0 01-1.5 1.5h-13A1.5 1.5 0 014 18z" />,
  keyboard: <><rect x="3" y="6.5" width="18" height="11" rx="2" /><path d="M7 10h.01M10.3 10h.01M13.7 10h.01M17 10h.01M8 14h8" /></>,
}
export const Icon = ({ name }: { name: string }) => name === 'play' ? <I solid><path d="M7.5 4.6a1 1 0 011.5-.9l11 7.4a1 1 0 010 1.7L9 20.3a1 1 0 01-1.5-.9z" /></I> : name === 'heart-on' ? <I solid>{D.heart}</I> : <I>{D[name] ?? D.more}</I>
