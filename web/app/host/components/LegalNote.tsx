// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { host } from '../../bridge'
import { t } from '../i18n'

// The short legal notices, in one place: a screen says which notice it needs (<LegalNote kind="games" />). The words are the
// server's (internal/legal/notices.json) for the notices WittyPlay's screens use; the "Legal" link opens the host's page.
const NOTICES: Record<string, string> = {
  general: "Media on this server comes from its owner and from third parties. None of it is provided, hosted, owned, endorsed or checked by the WittyMediaServer project, its contributors or affiliates.",
  webResults: "These results come from third-party services on the web. They aren't created by, associated with, endorsed by or checked by the WittyMediaServer project, its contributors or affiliates.",
  metadata: "Details and artwork come from the media's own files or from third-party services, and the media belongs to whoever added it. None of this is created by, associated with, endorsed by or checked by the WittyMediaServer project, its contributors or affiliates.",
  games: "Game files are supplied by this server's owner: the WittyMediaServer project provides no games, ROMs or BIOS files. Game details come from third parties. None of this is created by, associated with, endorsed by or checked by the project, its contributors or affiliates. Games can contain flashing images.",
  cores: "Cores are third-party programs under their own licenses. They aren't created by, associated with, endorsed by or checked by the WittyMediaServer project, its contributors or affiliates. You choose what to install, and no games or BIOS files come with them.",
  logos: "Logos here were downloaded from Wikimedia Commons because this server's owner asked for them, were named by a channel list the owner added, or were uploaded by the owner, and they stay on this server. They're trademarks of their owners, shown only to name who made something. They, and the companies they belong to, aren't associated with, endorsed by or checked by the WittyMediaServer project, its contributors or affiliates.",
  logosBrief: "Logos are their owners' trademarks, shown only to name who made something, and the owners have no part in this.",
  flashing: "This can show flashing lights and fast-changing patterns, which may affect people with photosensitive conditions.",
}

export type LegalKind = keyof typeof NOTICES | (string & {})

export default function LegalNote({ kind, className }: { kind: LegalKind; className?: string; newTab?: boolean }) {
  const text = NOTICES[kind] ?? NOTICES.general
  const go = (e: { preventDefault: () => void }) => { e.preventDefault(); void host().navigate({ page: 'settings', params: { section: 'legal' } }).catch(() => {}) }
  return (
    <p className={'legal-note' + (className ? ' ' + className : '')} role="note" aria-label={t('Legal notice')} data-legal={kind}>
      {text}{' '}
      <a href="#/settings/legal" onClick={go} aria-label={t('Read the legal notes on this')}>{t('Legal')}</a>
    </p>
  )
}
