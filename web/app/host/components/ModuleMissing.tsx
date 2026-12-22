// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { t } from '../i18n'

// What a page shows when something it needs isn't on this server. A view runs inside the module it belongs to, so the module is
// there; this is for a route the module doesn't answer (older or newer than the page).
export function ModuleMissing({ what, onReady }: { ids?: string[]; what?: string; onReady?: () => void }) {
  return (
    <div className="empty wp-empty" role="alert">
      <h2 className="empty-title">{what ? t('{what} isn’t available', { what }) : t('This isn’t available here')}</h2>
      <p className="muted">{t('The module may need updating. Check the Module store for an update.')}</p>
      {onReady && <button type="button" className="btn" onClick={onReady}>{t('Try again')}</button>}
    </div>
  )
}
