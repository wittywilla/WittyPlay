// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Custom cores: cores an administrator adds, staged, test-loaded and approved (Go's api/custom.go).

use crate::app::App;
use std::time::{Duration, Instant};
use witty::host::HostClient;

/// The setting that says custom cores are on.
pub const SETTING_CUSTOM_CORES: &str = "gamingCustomCores";
/// Keeps custom cores off whatever the settings say, for whoever runs the machine when that isn't
/// the same person as this server's administrator.
pub const LOCK_CUSTOM_CORES: &str = "WMS_GAMING_NO_CUSTOM_CORES";
/// The capability the host grants a module it lets run native code: what Go's "machine switch"
/// (`WMS_GAMING_CUSTOM_CORES`, in the host's hello) became under module API 7.
pub const NATIVE_RUN: &str = "native.run";

/// The machine's owner has locked custom cores off.
pub fn custom_locked(app: &App) -> bool {
    app.engine().ok().and_then(|e| e.opts.custom_locked).unwrap_or_else(|| std::env::var(LOCK_CUSTOM_CORES).as_deref() == Ok("1"))
}

/// The machine's owner has said custom cores may be used here, and nothing on the machine locks
/// them off. The host says so in its hello; its answer is kept for a minute.
pub async fn custom_allowed(app: &App, host: &HostClient) -> bool {
    let Ok(e) = app.engine() else { return false };
    if let Some(v) = e.opts.native_allowed {
        return v;
    }
    let last = *e.machine.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, v)) = last
        && at.elapsed() < Duration::from_secs(60)
    {
        return v;
    }
    match host.hello().await {
        Ok(h) => {
            let v = h.capabilities.iter().any(|c| c == NATIVE_RUN);
            *e.machine.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), v));
            v
        }
        Err(_) => last.is_some_and(|(_, v)| v), // what it said last, if anything
    }
}

/// Custom cores are on: boxed in on this system, not locked off, allowed here, and an
/// administrator turned them on.
pub async fn custom_cores_on(app: &App, host: &HostClient) -> bool {
    let sandboxed = app.engine().ok().and_then(|e| e.opts.sandboxed).unwrap_or_else(|| wittyplay_stream::sandbox::sandbox_strength().1);
    if !sandboxed || custom_locked(app) || !custom_allowed(app, host).await {
        return false;
    }
    app.config::<bool>(SETTING_CUSTOM_CORES).ok().flatten().unwrap_or(false)
}

/// Writes an audit row about a core, and the log (Go's `auditCore`). A row that can't be written is
/// only logged.
pub async fn audit_core(host: &HostClient, who: &crate::web::Who, action: &str, core: &str, detail: &str) {
    let detail: String =
        if detail.len() > 800 { detail.char_indices().take_while(|(i, _)| *i < 800).map(|(_, c)| c).collect() } else { detail.to_string() };
    let entry = witty::host::AuditEntry { action: action.into(), target: Some(core.into()), detail: Some(detail.clone()), person: None };
    if let Err(e) = host.add_audit(&entry).await {
        tracing::warn!(cat = "games", err = %e.detail, "could not write an audit row");
    }
    tracing::info!(cat = "games", kind = "custom core", action, by = who.id, core, detail = %detail, "audit record");
}
