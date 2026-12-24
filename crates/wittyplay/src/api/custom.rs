// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Custom cores: an administrator's own libretro cores, and custom consoles to play with them. A core is native code that will run on this machine, so:
//!
//! - only an adult administrator gets here, and adding one asks for the password again: the host
//!   checks it on the routes that carry `x-witty-confirm`, and each of them refuses a call without it;
//! - it is test-loaded in a runner process, boxed in like a game, before anyone can approve it, and
//!   always runs in one afterwards. This process never loads it;
//! - its SHA-256 is approved, and a file that no longer matches doesn't run again until an
//!   administrator looks at it;
//! - the whole thing can be off, and is until someone turns it on. Turning it on takes the machine's
//!   say first (the host's `native.run` capability, which a lock on the machine turns off), and a
//!   lock beats everything.
//!
//! What happened is written in the server's audit log, so it stays whatever happens to WittyPlay.

use super::AppState;
use crate::app::App;
use crate::custom::{
    CoreReport, CustomCore, HOW_TO_ALLOW, SETTING_CUSTOM_CORES, STAGE_LIFE, StagedCore, apply_info_to_report, audit_core, build_report,
    core_license, core_play_totals, core_versions, custom_allowed, custom_core_row, custom_core_rows, custom_cores_on, custom_locked,
    custom_state, now, prune_versions, publish_custom_consoles, sandbox_state, save_custom_core, stored_consoles, test_load,
};
use crate::decide::{SETTING_CORES, preferred_cores};
use crate::platforms::{host_goarch, host_goos, only_cores_for};
use crate::web::{Done, Fail, Who, body, done, first};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path as FsPath, PathBuf};
use std::sync::PoisonError;
use std::time::Instant;
use witty::host::HostClient;
use witty::web::{Path, Query, Response, Router, State, get, post};
use witty::{Cx, Problem};
use wittyplay_core::consoles::{CONSOLES, Console, by_id, custom_consoles};
use wittyplay_core::customconsoles::{
    MAX_CUSTOM_CONSOLE_JSON, MAX_CUSTOM_CONSOLES, custom_console_input, is_custom_console, parse_custom_console,
};
use wittyplay_cores::{Binary, Info, clean_text, offered, valid_custom_id};

/// The routes.
pub fn routes() -> Router<std::sync::Arc<App>> {
    Router::new()
        .route("/gaming/custom", get(custom_get))
        .route("/gaming/custom/enabled", witty::web::put(custom_enable))
        .route("/gaming/custom/staged/upload", post(stage_upload))
        .route("/gaming/custom/staged/url", post(stage_url))
        .route("/gaming/custom/staged/placed", post(stage_placed))
        .route("/gaming/custom/staged/{token}/approve", post(stage_approve))
        .route("/gaming/custom/staged/{token}", witty::web::delete(stage_cancel))
        .route("/gaming/custom/cores/{id}", witty::web::put(core_put).delete(core_delete))
        .route("/gaming/custom/cores/{id}/reapprove", post(core_reapprove))
        .route("/gaming/custom/cores/{id}/rollback", post(core_rollback))
        .route("/gaming/custom/cores/{id}/files", post(core_files))
        .route("/gaming/custom/consoles", post(console_post))
        .route("/gaming/custom/consoles/{id}", witty::web::put(console_put).delete(console_delete))
}

const STAGE_BUSY: &str = "Another core is being tested right now. Try again when it's finished.";

// ---- who may, and whether it's on ----

/// Lets a call through from an adult administrator while custom cores are on. Kids and guest
/// profiles are never administrators; this says so again, so a change elsewhere can't quietly open
/// this up.
async fn custom_on(app: &App, host: &HostClient, who: &Who) -> Result<(), Fail> {
    who.admin_only()?;
    if !who.profile.is_empty() && who.profile != "adult" {
        return Err(Fail::new(403, "PLAY403", "admin only"));
    }
    if !custom_cores_on(app, host).await {
        return Err(Fail::new(409, "PLAY409", "Custom cores are turned off on this server. Turn them on in Settings, Consoles & cores."));
    }
    Ok(())
}

/// An account's name, for "added by"; "" when the server doesn't say.
async fn user_name(app: &App, host: &HostClient, id: i64) -> String {
    let id = app.person_id(id);
    host.list_users().await.ok().and_then(|u| u.users.into_iter().find(|u| u.id == id)).map(|u| u.name).unwrap_or_default()
}

/// Makes a message from the file checks read as one: they're written to be joined onto others, and
/// this one stands alone on the page.
pub fn sentence(s: &str) -> String {
    let Some(first) = s.chars().next() else { return String::new() };
    let mut out: String = first.to_uppercase().chain(s.chars().skip(1)).collect();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// Answers for a file that was refused, and writes it down.
async fn stage_error(host: &HostClient, who: &Who, err: &str, name: &str) -> Fail {
    audit_core(host, who, "add-refused", name, err).await;
    Fail::new(422, "PLAY422", sentence(err))
}

// ---- GET /gaming/custom ----

#[derive(Serialize)]
struct CustomConsoleView {
    #[serde(flatten)]
    console: wittyplay_core::customconsoles::CustomConsole,
    games: i64,
    libraries: i64,
}

#[derive(Serialize)]
struct PickOption {
    id: String,
    name: String,
}

/// How many games the server has for each console, and how many games libraries hold some.
async fn console_counts(host: &HostClient) -> (std::collections::HashMap<String, i64>, std::collections::HashMap<String, i64>) {
    let mut games: std::collections::HashMap<String, i64> = Default::default();
    let mut libs: std::collections::HashMap<String, i64> = Default::default();
    if let Ok(l) = host.list_libraries().await {
        for lib in l.libraries.iter().filter(|l| l.kind == "games") {
            for (c, n) in super::consoles::library_counts(host, &lib.id).await {
                *games.entry(c.clone()).or_insert(0) += n;
                *libs.entry(c).or_insert(0) += 1;
            }
        }
    }
    (games, libs)
}

/// `GET /gaming/custom`: everything the settings page needs for this section.
pub async fn do_get(app: &App, host: &HostClient, who: &Who) -> Done {
    who.admin_only()?;
    let e = app.engine()?;
    let (why, sandboxed) = sandbox_state(app);
    let allowed = custom_allowed(app, host).await;
    let locked = custom_locked(app);
    let enabled = custom_cores_on(app, host).await;
    if enabled {
        // The page says to put files here, so it has to exist on a new server.
        let _ = std::fs::create_dir_all(&e.cores.dir);
    }
    let totals = core_play_totals(app);
    let prefs = preferred_cores(app);
    let mut cores = Vec::new();
    for mut c in custom_core_rows(app) {
        c.state = custom_state(app, host, &c).await;
        c.versions = core_versions(app, &c);
        c.plays = totals.get(&c.id).cloned().unwrap_or_default();
        c.running = app.play.manager.using_core(&e.custom.store.core_path(&c.id, &c.sha256).to_string_lossy());
        c.default_for = prefs.iter().filter(|(_, id)| **id == c.id).map(|(console, _)| console.clone()).collect();
        c.default_for.sort();
        cores.push(c);
    }
    let stored = stored_consoles(app);
    let consoles: Vec<CustomConsoleView> = if stored.is_empty() {
        Vec::new()
    } else {
        let (games, libs) = console_counts(host).await;
        stored
            .iter()
            .map(|s| {
                let live = by_id(&s.console.id).unwrap_or_else(|| s.console.clone());
                CustomConsoleView {
                    console: custom_console_input(&live, &s.listed),
                    games: games.get(&s.console.id).copied().unwrap_or(0),
                    libraries: libs.get(&s.console.id).copied().unwrap_or(0),
                }
            })
            .collect()
    };
    let placed = if enabled { placed_files(app) } else { Vec::new() };
    let (mut pad, mut other): (Vec<PickOption>, Vec<PickOption>) = (Vec::new(), Vec::new());
    for c in CONSOLES.iter().filter(|c| !c.hidden) {
        pad.push(PickOption { id: c.id.clone(), name: c.name.clone() });
        let mut c = c.clone();
        only_cores_for(&mut c, &e.host_os, |id| e.cores.find(id).is_some());
        for core in &c.cores {
            if !other.iter().any(|o| o.id == core.id) {
                other.push(PickOption { id: core.id.clone(), name: core.name.clone() });
            }
        }
    }
    let audit = host
        .list_audit(&witty::host::ListAuditParams { limit: Some(200), cursor: None })
        .await
        .ok()
        .map(|p| serde_json::to_value(p.rows).unwrap_or_default())
        .unwrap_or_else(|| json!([]));
    let limits = e.custom.limits();
    Ok((
        200,
        json!({
            "enabled": enabled,
            "locked": locked,
            "canEnable": sandboxed && !locked && allowed,
            "needsSwitch": !allowed,
            "sandbox": why,
            "haveRunner": app.rooms().is_some(),
            "platform": Binary { os: host_goos().into(), arch: host_goarch().into(), ..Binary::default() }.describe(),
            "libraryExt": wittyplay_cores::library_ext(),
            "maxUploadMB": limits.package >> 20,
            "coresDir": e.cores.dir,
            "systemDir": app.system_dir()?,
            "cores": cores,
            "consoles": consoles,
            "placed": placed,
            "audit": audit,
            "padChoices": pad,
            "otherCores": other,
        }),
    ))
}

// A locked-off machine is reported as `locked`, which is true only when the lock is set; the lock
// is dropped from the answer otherwise.
fn drop_false_lock(mut v: Value) -> Value {
    if v["locked"] == Value::Bool(false) {
        v.as_object_mut().map(|m| m.remove("locked"));
    }
    v
}

/// What's waiting in the cores folders. A core this server installed itself isn't waiting for
/// anything.
fn placed_files(app: &App) -> Vec<wittyplay_cores::PlacedFile> {
    let Ok(e) = app.engine() else { return Vec::new() };
    let installed: Vec<String> = e
        .cores
        .list()
        .iter()
        .filter(|c| !c.sha256.is_empty() && c.source != wittyplay_cores::SOURCE_CUSTOM)
        .filter_map(|c| c.path.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    e.custom.store.list_placed().into_iter().filter(|p| !(p.ours && installed.contains(&p.name))).collect()
}

// ---- PUT /gaming/custom/enabled ----

#[derive(Deserialize, Default)]
struct EnableBody {
    #[serde(default)]
    enabled: bool,
}

/// `PUT /gaming/custom/enabled {enabled}`, with the password (the host asks). Turning this on takes
/// the password; turning it off, which only ever makes things safer, doesn't.
pub async fn do_enable(app: &App, host: &HostClient, who: &Who, raw: &[u8]) -> Done {
    who.admin_only()?;
    let b: EnableBody = body(raw, 4096)?;
    if b.enabled {
        if custom_locked(app) {
            return Err(Fail::new(403, "PLAY403", HOW_TO_ALLOW));
        }
        if !custom_allowed(app, host).await {
            return Err(Fail::new(
                403,
                "PLAY403",
                "Custom cores have to be allowed on the machine first: the server's owner can let this module run native code (the native.run capability).",
            ));
        }
        let (why, sandboxed) = sandbox_state(app);
        if !sandboxed {
            return Err(Fail::new(
                403,
                "PLAY403",
                format!("Custom cores can't be used on this system: the only thing boxing a core in here would be {why}."),
            ));
        }
    }
    app.set_config(SETTING_CUSTOM_CORES, Some(&b.enabled))?;
    audit_core(host, who, if b.enabled { "turned-on" } else { "turned-off" }, "", "").await;
    publish_custom_consoles(app);
    Ok((200, json!({"enabled": b.enabled})))
}

// ---- adding a core: staging ----

/// Test-loads the file, builds the report and holds it for approval: what every way of adding a core
/// ends with.
async fn finish_stage(app: &App, host: &HostClient, who: &Who, st: wittyplay_cores::Staged, replaces: &str, expect: &str) -> Done {
    let e = app.engine()?;
    let cs = &e.custom;
    let expect = expect.trim().to_lowercase();
    if !expect.is_empty() && expect != st.sha256 && expect != st.download_sha {
        cs.store.discard(&st);
        audit_core(host, who, "add-refused", &st.orig_name, &format!("not the SHA-256 that was expected: {}", st.sha256)).await;
        return Err(Fail::new(422, "PLAY422", format!("This isn't the file you expected: its SHA-256 is {}.", st.sha256)));
    }
    if !replaces.is_empty() && custom_core_row(app, replaces).is_none() {
        cs.store.discard(&st);
        return Err(Fail::not_found("the core being replaced isn't here"));
    }
    let res = match test_load(app, &st.library, &st.dir.join("box")).await {
        Ok(r) => r,
        Err(err) => {
            cs.store.discard(&st);
            audit_core(host, who, "test-load-failed", &st.orig_name, &format!("{}: {} sha256 {}", err.kind, err.reason, st.sha256)).await;
            return Ok((422, json!({"error": err.reason, "kind": err.kind, "sha256": st.sha256})));
        }
    };
    let report = build_report(&e.system, &st, &res, replaces);
    {
        let mut staged = cs.staged.lock().unwrap_or_else(PoisonError::into_inner);
        let old: Vec<String> = staged.iter().filter(|(_, s)| s.created.elapsed() > STAGE_LIFE).map(|(t, _)| t.clone()).collect();
        for t in old {
            if let Some(s) = staged.remove(&t) {
                cs.store.discard(&s.s);
            }
        }
        staged.insert(
            st.token.clone(),
            StagedCore { s: st.clone(), report: report.clone(), owner: who.id, replaces: replaces.to_string(), created: Instant::now() },
        );
    }
    audit_core(host, who, "test-load-passed", &report.id, &format!("{} {}, sha256 {}", report.name, report.version, st.sha256)).await;
    Ok((201, json!({"token": st.token, "report": report, "replaces": replaces})))
}

/// `POST /gaming/custom/staged/upload?name=&replaces=&sha256=`: the file as the body.
pub async fn do_stage_upload(app: &App, host: &HostClient, who: &Who, name: &str, replaces: &str, sha256: &str, data: Bytes) -> Done {
    custom_on(app, host, who).await?;
    let e = app.engine()?;
    let Some(_slot) = e.custom.take_slot() else { return Err(Fail::new(429, "PLAY429", STAGE_BUSY)) };
    if data.is_empty() {
        return Err(Fail::bad("the request has no file in it"));
    }
    if data.len() as u64 > e.custom.limits().package + (1 << 20) {
        audit_core(host, who, "add-refused", "", "too large").await;
        return Err(Fail::new(413, "PLAY413", "This file is larger than a core may be."));
    }
    let store = e.custom.store.clone();
    let n = name.to_string();
    let staged = tokio::task::spawn_blocking(move || store.stage_reader(std::io::Cursor::new(data), &n))
        .await
        .map_err(|x| Fail::failed("the file couldn't be read", x))?;
    match staged {
        Ok(st) => finish_stage(app, host, who, st, replaces, sha256).await,
        Err(err) => Err(stage_error(host, who, &err.to_string(), &clean_text(name, 120)).await),
    }
}

#[derive(Deserialize, Default)]
struct UrlBody {
    #[serde(default)]
    url: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    replaces: String,
}

/// `POST /gaming/custom/staged/url {url, sha256?, replaces?}`, with the password (the host asks).
/// The address is fetched only on the internet.
pub async fn do_stage_url(app: &App, host: &HostClient, who: &Who, raw: &[u8]) -> Done {
    custom_on(app, host, who).await?;
    let b: UrlBody = body(raw, 8192)?;
    let e = app.engine()?;
    let Some(_slot) = e.custom.take_slot() else { return Err(Fail::new(429, "PLAY429", STAGE_BUSY)) };
    let store = e.custom.store.clone();
    let url = b.url.clone();
    let staged =
        tokio::task::spawn_blocking(move || store.stage_url(&url)).await.map_err(|x| Fail::failed("the address couldn't be fetched", x))?;
    match staged {
        Ok(st) => finish_stage(app, host, who, st, &b.replaces, &b.sha256).await,
        Err(err) => Err(stage_error(host, who, &err.to_string(), &clean_text(&b.url, 300)).await),
    }
}

#[derive(Deserialize, Default)]
struct PlacedBody {
    #[serde(default)]
    key: String,
    #[serde(default)]
    replaces: String,
}

/// `POST /gaming/custom/staged/placed {key, replaces?}`: the key is one `GET /gaming/custom` listed,
/// so no request ever names a path.
pub async fn do_stage_placed(app: &App, host: &HostClient, who: &Who, raw: &[u8]) -> Done {
    custom_on(app, host, who).await?;
    let b: PlacedBody = body(raw, 8192)?;
    let e = app.engine()?;
    let Some(_slot) = e.custom.take_slot() else { return Err(Fail::new(429, "PLAY429", STAGE_BUSY)) };
    let store = e.custom.store.clone();
    let key = b.key.clone();
    let staged =
        tokio::task::spawn_blocking(move || store.stage_placed(&key)).await.map_err(|x| Fail::failed("the file couldn't be read", x))?;
    match staged {
        Ok(st) => finish_stage(app, host, who, st, &b.replaces, "").await,
        Err(err) => Err(stage_error(host, who, &err.to_string(), &clean_text(&b.key, 200)).await),
    }
}

/// A stage this person made. To anyone else it doesn't exist.
fn find_stage(app: &App, who: &Who, token: &str) -> Option<(wittyplay_cores::Staged, CoreReport, String)> {
    let e = app.engine().ok()?;
    let mut staged = e.custom.staged.lock().unwrap_or_else(PoisonError::into_inner);
    let st = staged.get(token)?;
    if st.owner != who.id {
        return None;
    }
    if st.created.elapsed() > STAGE_LIFE {
        let s = staged.remove(token)?;
        e.custom.store.discard(&s.s);
        return None;
    }
    Some((st.s.clone(), st.report.clone(), st.replaces.clone()))
}

/// A core of somebody's that waits for their answer.
pub struct Waiting {
    /// What approves it.
    pub token: String,
    /// What its test found.
    pub report: CoreReport,
    /// The core it replaces, or "".
    pub replaces: String,
}

/// What this person has waiting for an answer.
pub fn staged_for(app: &App, who: &Who) -> Vec<Waiting> {
    if !who.admin {
        return Vec::new();
    }
    let Ok(e) = app.engine() else { return Vec::new() };
    let mine: Vec<String> = {
        let staged = e.custom.staged.lock().unwrap_or_else(PoisonError::into_inner);
        staged.iter().filter(|(_, s)| s.owner == who.id).map(|(t, _)| t.clone()).collect()
    };
    mine.into_iter()
        .filter_map(|token| find_stage(app, who, &token).map(|(_, report, replaces)| Waiting { token, report, replaces }))
        .collect()
}

/// `DELETE /gaming/custom/staged/{token}`.
pub fn do_stage_cancel(app: &App, who: &Who, token: &str) -> Done {
    who.admin_only()?;
    if find_stage(app, who, token).is_none() {
        return Err(Fail::not_found("not found"));
    }
    let e = app.engine()?;
    if let Some(s) = e.custom.staged.lock().unwrap_or_else(PoisonError::into_inner).remove(token) {
        e.custom.store.discard(&s.s);
    }
    Ok((200, json!({"ok": true})))
}

// ---- adding a core: approval ----

#[derive(Deserialize, Default)]
struct CoreSettings {
    name: Option<String>,
    license: Option<String>,
    note: Option<String>,
    consoles: Option<Vec<String>>,
    #[serde(rename = "defaultFor")]
    default_for: Option<Vec<String>>,
}

/// Says which consoles can be assigned: any that exists and isn't hidden.
fn check_consoles(list: &[String]) -> Result<(), String> {
    if list.len() > 200 {
        return Err("that's too many consoles".into());
    }
    for id in list {
        if by_id(id).is_none_or(|c| c.hidden && !crate::consoles::testing_games()) {
            return Err(format!("{:?} isn't a console on this server", clean_text(id, 60)));
        }
    }
    Ok(())
}

/// Puts settings from a request on a core, checking them.
fn apply_core_settings(c: &mut CustomCore, b: &CoreSettings, info: Option<&Info>) -> Result<(), String> {
    if let Some(n) = &b.name {
        let name = clean_text(n, 120);
        if name.is_empty() {
            return Err("a core needs a name".into());
        }
        c.name = name;
    }
    if let Some(n) = &b.note {
        c.note = clean_text(n, 2000);
    }
    if let Some(list) = &b.consoles {
        check_consoles(list)?;
        let mut l = list.clone();
        l.sort();
        l.dedup();
        c.consoles = l;
    }
    let typed = match (&b.license, c.license_source.as_str()) {
        (Some(l), _) => clean_text(l, 200),
        (None, "admin") => c.license.clone(),
        _ => String::new(),
    };
    (c.license, c.license_source, c.non_commercial) = core_license(&c.id, &c.report.file, &c.report.name, info, &typed);
    Ok(())
}

/// Makes a core the default for these consoles, and no others.
fn set_core_defaults(app: &App, c: &CustomCore, list: &[String]) -> Result<(), Fail> {
    let mut prefs = preferred_cores(app);
    prefs.retain(|console, id| *id != c.id || list.contains(console));
    for console in list {
        if !c.consoles.contains(console) {
            return Err(Fail::bad(format!("it has to be assigned to {} before it can be the default", clean_text(console, 60))));
        }
        prefs.insert(console.clone(), c.id.clone());
    }
    app.set_config(SETTING_CORES, Some(&prefs))
}

#[derive(Deserialize, Default)]
struct ApproveBody {
    #[serde(flatten)]
    settings: CoreSettings,
    #[serde(default)]
    id: String,
    #[serde(default)]
    acknowledged: bool,
}

/// `POST /gaming/custom/staged/{token}/approve {id?, acknowledged, name?, license?, note?, consoles?,
/// defaultFor?}`. Whoever got here gave their password to start this; the token ties the two
/// together.
pub async fn do_approve(app: &App, host: &HostClient, who: &Who, token: &str, raw: &[u8]) -> Done {
    custom_on(app, host, who).await?;
    let Some((st, report, replaces)) = find_stage(app, who, token) else {
        return Err(Fail::not_found("This test has expired, or was for someone else. Add the core again."));
    };
    let b: ApproveBody = body(raw, 65536)?;
    if !b.acknowledged {
        return Err(Fail::bad("Please confirm that you understand this core runs as code on this server."));
    }
    // Windows' Smart App Control would refuse to load an unsigned file: said now, not at Play.
    if let Err(e) = wittyplay_appcontrol::check_install(&st.library, "this core", "Ask the core's author for a signed build.") {
        return Err(Fail::new(409, "PLAY409", e.to_string()));
    }
    let e = app.engine()?;
    let id = if !replaces.is_empty() {
        replaces.clone()
    } else if !b.id.is_empty() {
        b.id.clone()
    } else {
        report.id.clone()
    };
    if !valid_custom_id(&id) {
        return Err(Fail::bad("A core's name can only have small letters, numbers, dashes and underscores."));
    }
    if offered(&id) {
        return Err(Fail::new(
            409,
            "PLAY409",
            format!("{id:?} is a core in this server's own list. Give this one another name, so nobody takes it for that."),
        ));
    }
    let existing = custom_core_row(app, &id);
    let replacing = existing.is_some();
    if replacing && replaces != id {
        return Err(Fail::new(
            409,
            "PLAY409",
            format!("A core called {id:?} is already here. Replace it from its own card, or give this one another name."),
        ));
    }
    let when = now();
    let mut c = existing.unwrap_or_else(|| CustomCore { id: id.clone(), added_at: when, consoles: Vec::new(), ..CustomCore::default() });
    (c.name, c.version, c.sha256, c.size, c.report) =
        (report.name.clone(), report.version.clone(), st.sha256.clone(), i64::try_from(st.size).unwrap_or(0), report);
    (c.source, c.source_url, c.added_by) = (st.source.clone(), st.source_url.clone(), user_name(app, host, who.id).await);
    c.report.id = id.clone();
    apply_core_settings(&mut c, &b.settings, st.info.as_ref()).map_err(Fail::bad)?;
    // Nothing past this point can be cancelled by a second approval.
    if e.custom.staged.lock().unwrap_or_else(PoisonError::into_inner).remove(token).is_none() {
        return Err(Fail::not_found("This test has already been used."));
    }
    let store = e.custom.store.clone();
    let (s2, id2) = (st.clone(), id.clone());
    let committed =
        tokio::task::spawn_blocking(move || store.commit(&s2, &id2)).await.map_err(|x| Fail::failed("the core couldn't be put away", x))?;
    let (added, kept) = match committed {
        Ok(v) => v,
        Err(err) => {
            e.custom.store.discard(&st);
            audit_core(host, who, "add-refused", &id, &err.to_string()).await;
            return Err(Fail::new(422, "PLAY422", err.to_string()));
        }
    };
    for f in &kept {
        c.report.warnings.push(format!("{f} is already in the BIOS folder, so that copy was kept and this package's wasn't used."));
    }
    c.system_files.extend(added);
    c.system_files.sort();
    c.system_files.dedup();
    save_custom_core(app, &mut c)?;
    app.db()?
        .lock()
        .execute(
            "INSERT INTO custom_core_versions(core_id, sha256, version, added_at) VALUES(?,?,?,?)
             ON CONFLICT(core_id, sha256) DO UPDATE SET version = excluded.version, added_at = excluded.added_at",
            rusqlite::params![id, c.sha256, c.version, when],
        )
        .map_err(|x| Fail::new(500, "PLAY500", x.to_string()))?;
    if let Some(list) = &b.settings.default_for {
        set_core_defaults(app, &c, list)?;
    }
    prune_versions(app, &c);
    publish_custom_consoles(app);
    let action = if replacing { "replaced" } else { "added" };
    audit_core(
        host,
        who,
        action,
        &id,
        &format!("{} {}, sha256 {}, from {} {}, consoles {}", c.name, c.version, c.sha256, c.source, c.source_url, c.consoles.join(",")),
    )
    .await;
    Ok((200, serde_json::to_value(&c).unwrap_or_default()))
}

// ---- changing a core ----

fn core_by_path(app: &App, id: &str) -> Result<CustomCore, Fail> {
    if !valid_custom_id(id) {
        return Err(Fail::not_found("not found"));
    }
    custom_core_row(app, id).ok_or_else(|| Fail::not_found("not found"))
}

/// `PUT /gaming/custom/cores/{id}`: its name, licence, note and consoles. The code doesn't change,
/// so this needs no password.
pub async fn do_core_put(app: &App, host: &HostClient, who: &Who, id: &str, raw: &[u8]) -> Done {
    custom_on(app, host, who).await?;
    let mut c = core_by_path(app, id)?;
    let b: CoreSettings = body(raw, 65536)?;
    let e = app.engine()?;
    let info = e.custom.store.read_version_info(&c.id, &c.sha256);
    apply_core_settings(&mut c, &b, info.as_ref()).map_err(Fail::bad)?;
    save_custom_core(app, &mut c)?;
    let defaults = match b.default_for {
        Some(d) => d,
        // A core taken off a console stops being its default.
        None => preferred_cores(app)
            .into_iter()
            .filter(|(console, cid)| *cid == c.id && c.consoles.contains(console))
            .map(|(console, _)| console)
            .collect(),
    };
    set_core_defaults(app, &c, &defaults)?;
    publish_custom_consoles(app);
    audit_core(
        host,
        who,
        "changed",
        &c.id,
        &format!("consoles {}, default for {}, license {}", c.consoles.join(","), defaults.join(","), c.license),
    )
    .await;
    Ok((200, serde_json::to_value(&c).unwrap_or_default()))
}

/// `DELETE /gaming/custom/cores/{id}`. Saves belong to accounts and games, not cores, so nothing of
/// anyone's goes with it. This works with custom cores turned off, because getting rid of a core
/// should never be harder than having one.
pub async fn do_core_delete(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    let c = core_by_path(app, id)?;
    let e = app.engine()?;
    if app.play.manager.using_core(&e.custom.store.core_path(&c.id, &c.sha256).to_string_lossy()) > 0 {
        return Err(Fail::new(409, "PLAY409", "A game is playing with this core right now. Stop it first."));
    }
    let mut prefs = preferred_cores(app);
    prefs.retain(|_, v| *v != c.id);
    app.set_config(SETTING_CORES, Some(&prefs))?;
    {
        let db = app.db()?;
        let conn = db.lock();
        for q in [
            "DELETE FROM game_core_choice WHERE core_id = ?",
            "DELETE FROM custom_core_versions WHERE core_id = ?",
            "DELETE FROM game_core_plays WHERE core_id = ?",
            "DELETE FROM custom_cores WHERE id = ?",
        ] {
            conn.execute(q, [&c.id]).map_err(|x| Fail::new(500, "PLAY500", x.to_string()))?;
        }
    }
    if let Err(err) = e.custom.store.remove_core(&c.id, &c.system_files) {
        tracing::warn!(cat = "games", core = %c.id, err = %err, "removing a core's files");
    }
    publish_custom_consoles(app);
    audit_core(host, who, "removed", &c.id, &format!("{} {}, sha256 {}", c.name, c.version, c.sha256)).await;
    Ok((200, json!({"ok": true})))
}

/// A folder for a test-load to write in, next to the version it tests.
fn make_box(parent: &FsPath) -> std::io::Result<PathBuf> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let _ = std::fs::create_dir_all(parent);
    loop {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let p = parent.join(format!(".box-{t:x}-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// Removes a folder when dropped.
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `POST /gaming/custom/cores/{id}/reapprove`, with the password (the host asks): someone has looked
/// at why a file changed and wants it. It has to pass a test-load again like a new file.
pub async fn do_reapprove(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    custom_on(app, host, who).await?;
    let mut c = core_by_path(app, id)?;
    let e = app.engine()?;
    let cs = &e.custom;
    let (store, cid, sum) = (cs.store.clone(), c.id.clone(), c.sha256.clone());
    let state =
        tokio::task::spawn_blocking(move || store.verify(&cid, &sum)).await.map_err(|x| Fail::failed("the file couldn't be read", x))?;
    match state.state.as_str() {
        "ok" => return Ok((200, serde_json::to_value(&c).unwrap_or_default())),
        "changed" => {}
        _ => {
            return Err(Fail::new(
                409,
                "PLAY409",
                "This core's file is gone or has been swapped for a link. Remove the core and add it again.",
            ));
        }
    }
    let boxed = make_box(cs.store.version_folder(&c.id, &c.sha256).parent().unwrap_or(FsPath::new(".")))
        .map_err(|x| Fail::new(500, "PLAY500", x.to_string()))?;
    let _clean = Cleanup(boxed.clone());
    let res = match test_load(app, &cs.store.core_path(&c.id, &c.sha256), &boxed).await {
        Ok(r) => r,
        Err(err) => {
            audit_core(host, who, "reapprove-failed", &c.id, &err.reason).await;
            return Err(Fail::new(422, "PLAY422", err.reason));
        }
    };
    let old = c.sha256.clone();
    std::fs::rename(cs.store.version_folder(&c.id, &old), cs.store.version_folder(&c.id, &state.found))
        .map_err(|x| Fail::new(500, "PLAY500", x.to_string()))?;
    let bin = wittyplay_cores::read_binary(&cs.store.core_path(&c.id, &state.found)).unwrap_or_default();
    (c.sha256, c.version) = (state.found.clone(), res.probe.version.clone());
    if !res.probe.name.is_empty() {
        c.report.name = res.probe.name.clone();
    }
    c.report.sha256 = state.found.clone();
    c.report.version = res.probe.version.clone();
    c.report.extensions = res.probe.extensions.clone();
    c.report.arch = bin.describe();
    c.report.binary = bin;
    if let Ok(m) = std::fs::metadata(cs.store.core_path(&c.id, &state.found)) {
        c.size = i64::try_from(m.len()).unwrap_or(0);
        c.report.size = m.len();
    }
    save_custom_core(app, &mut c)?;
    if let Err(err) = app.db()?.lock().execute(
        "UPDATE custom_core_versions SET sha256 = ?, version = ? WHERE core_id = ? AND sha256 = ?",
        rusqlite::params![state.found, res.probe.version, c.id, old],
    ) {
        tracing::warn!(cat = "games", err = %err, "recording a core's version");
    }
    audit_core(host, who, "reapproved", &c.id, &format!("was {old}, now {}", state.found)).await;
    Ok((200, serde_json::to_value(&c).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
struct RollbackBody {
    #[serde(default)]
    sha256: String,
}

fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `POST /gaming/custom/cores/{id}/rollback {sha256}`, with the password (the host asks): back to a
/// version kept from before. Nothing is thrown away, so this can be done again the other way.
pub async fn do_rollback(app: &App, host: &HostClient, who: &Who, id: &str, raw: &[u8]) -> Done {
    custom_on(app, host, who).await?;
    let mut c = core_by_path(app, id)?;
    let b: RollbackBody = body(raw, 4096)?;
    if !is_sha(&b.sha256) {
        return Err(Fail::bad("that isn't a version of this core"));
    }
    let version: Option<String> = app
        .db()?
        .lock()
        .query_row("SELECT version FROM custom_core_versions WHERE core_id = ? AND sha256 = ?", rusqlite::params![c.id, b.sha256], |r| {
            r.get(0)
        })
        .ok();
    let Some(version) = version else { return Err(Fail::not_found("that version isn't kept any more")) };
    let e = app.engine()?;
    let cs = &e.custom;
    let (store, cid, sum) = (cs.store.clone(), c.id.clone(), b.sha256.clone());
    let state =
        tokio::task::spawn_blocking(move || store.verify(&cid, &sum)).await.map_err(|x| Fail::failed("the file couldn't be read", x))?;
    if state.state != "ok" {
        return Err(Fail::new(409, "PLAY409", "That version's file has changed or gone, so it can't be used."));
    }
    let boxed = make_box(cs.store.version_folder(&c.id, &b.sha256).parent().unwrap_or(FsPath::new(".")))
        .map_err(|x| Fail::new(500, "PLAY500", x.to_string()))?;
    let _clean = Cleanup(boxed.clone());
    if let Err(err) = test_load(app, &cs.store.core_path(&c.id, &b.sha256), &boxed).await {
        audit_core(host, who, "rollback-failed", &c.id, &err.reason).await;
        return Err(Fail::new(422, "PLAY422", err.reason));
    }
    let old = c.sha256.clone();
    (c.sha256, c.version) = (b.sha256.clone(), version.clone());
    (c.report.sha256, c.report.version) = (b.sha256.clone(), version);
    if let Ok(m) = std::fs::metadata(cs.store.core_path(&c.id, &b.sha256)) {
        c.size = i64::try_from(m.len()).unwrap_or(0);
        c.report.size = m.len();
    }
    save_custom_core(app, &mut c)?;
    audit_core(host, who, "rolled-back", &c.id, &format!("from {old} to {}", b.sha256)).await;
    Ok((200, serde_json::to_value(&c).unwrap_or_default()))
}

/// `POST /gaming/custom/cores/{id}/files?name=`, with the password (the host asks): a core's `.info`
/// file, or a `.zip` with `assets/` or `system/` folders, as the body. The core's own file can't
/// change this way.
pub async fn do_files(app: &App, host: &HostClient, who: &Who, id: &str, name: &str, data: Bytes) -> Done {
    custom_on(app, host, who).await?;
    let mut c = core_by_path(app, id)?;
    let e = app.engine()?;
    let cs = &e.custom;
    let Some(_slot) = cs.take_slot() else { return Err(Fail::new(429, "PLAY429", STAGE_BUSY)) };
    if data.is_empty() {
        return Err(Fail::bad("the request has no file in it"));
    }
    if data.len() as u64 > cs.limits().package + (1 << 20) {
        audit_core(host, who, "add-refused", &c.id, "too large").await;
        return Err(Fail::new(413, "PLAY413", "This file is larger than a core may be."));
    }
    let (store, n, cid, sum) = (cs.store.clone(), name.to_string(), c.id.clone(), c.sha256.clone());
    let added = tokio::task::spawn_blocking(move || store.add_extras(std::io::Cursor::new(data), &n, &cid, &sum))
        .await
        .map_err(|x| Fail::failed("the file couldn't be read", x))?;
    let (added, kept) = match added {
        Ok(v) => v,
        Err(err) => return Err(stage_error(host, who, &err.to_string(), &c.id).await),
    };
    c.system_files.extend(added.iter().cloned());
    c.system_files.sort();
    c.system_files.dedup();
    if let Some(info) = cs.store.read_version_info(&c.id, &c.sha256) {
        apply_info_to_report(&e.system, &mut c, &info);
        let typed = if c.license_source == "admin" { c.license.clone() } else { String::new() };
        (c.license, c.license_source, c.non_commercial) = core_license(&c.id, &c.report.file, &c.report.name, Some(&info), &typed);
    }
    if cs.store.assets_path(&c.id, &c.sha256).is_some() {
        c.report.assets = c.report.assets.max(1);
    }
    c.report.system_files += added.len();
    save_custom_core(app, &mut c)?;
    audit_core(host, who, "files-added", &c.id, &clean_text(name, 120)).await;
    Ok((200, json!({"core": c, "added": added, "kept": kept})))
}

// ---- custom consoles ----

/// Saves one console from the JSON that describes it (`id` is "" for a new one).
async fn save_custom_console(app: &App, id: &str, raw: &[u8]) -> Result<Console, Fail> {
    if raw.len() > MAX_CUSTOM_CONSOLE_JSON {
        return Err(Fail::bad("this is too long to be one console"));
    }
    let input = parse_custom_console(raw).map_err(Fail::bad)?;
    let others: Vec<Console> = custom_consoles().into_iter().filter(|c| c.id != id).collect();
    if id.is_empty() && others.len() >= MAX_CUSTOM_CONSOLES {
        return Err(Fail::new(409, "PLAY409", "That's as many custom consoles as a server can have."));
    }
    let c = input.validate(id, &others).map_err(Fail::bad)?;
    for core in &input.cores {
        if !offered(core) && custom_core_row(app, core).is_none() {
            return Err(Fail::bad(format!("{core:?} isn't a core this server has heard of")));
        }
    }
    let data = serde_json::to_string(&c).map_err(|e| Fail::failed("the console couldn't be kept", e))?;
    let when = now();
    app.db()?
        .lock()
        .execute(
            "INSERT INTO custom_consoles(id, data, aliases, cores, created_at, updated_at) VALUES(?,?,?,?,?,?)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data, aliases = excluded.aliases, cores = excluded.cores, updated_at = excluded.updated_at",
            rusqlite::params![c.id, data, serde_json::to_string(&c.aliases).unwrap_or_default(), serde_json::to_string(&input.cores).unwrap_or_default(), when, when],
        )
        .map_err(|x| Fail::new(500, "PLAY500", x.to_string()))?;
    publish_custom_consoles(app);
    Ok(c)
}

/// `POST /gaming/custom/consoles`: one console as JSON, from the form or pasted in.
pub async fn do_console_post(app: &App, host: &HostClient, who: &Who, raw: &[u8]) -> Done {
    custom_on(app, host, who).await?;
    let c = save_custom_console(app, "", raw).await?;
    audit_core(host, who, "console-added", "", &format!("{}: {}", c.id, c.name)).await;
    Ok((201, serde_json::to_value(by_id(&c.id)).unwrap_or_default()))
}

/// `PUT /gaming/custom/consoles/{id}`.
pub async fn do_console_put(app: &App, host: &HostClient, who: &Who, id: &str, raw: &[u8]) -> Done {
    custom_on(app, host, who).await?;
    if !is_custom_console(id) || by_id(id).is_none() {
        return Err(Fail::not_found("not found"));
    }
    let c = save_custom_console(app, id, raw).await?;
    audit_core(host, who, "console-changed", "", &format!("{}: {}", c.id, c.name)).await;
    Ok((200, serde_json::to_value(by_id(&c.id)).unwrap_or_default()))
}

/// `DELETE /gaming/custom/consoles/{id}`. A library holding games for it has to be changed first;
/// its games have nowhere sensible to go otherwise.
pub async fn do_console_delete(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    if !is_custom_console(id) || by_id(id).is_none() {
        return Err(Fail::not_found("not found"));
    }
    if let Err(p) = host.list_libraries().await {
        return Err(Fail::host(&p, 503, "PLAY503", "The server couldn't say which libraries are set to this console. Try again."));
    }
    let libs = console_counts(host).await.1.get(id).copied().unwrap_or(0);
    if libs > 0 {
        return Err(Fail::new(
            409,
            "PLAY409",
            format!("{libs} {} set to this console. Change or remove them first.", if libs == 1 { "library is" } else { "libraries are" }),
        ));
    }
    app.db()?.lock().execute("DELETE FROM custom_consoles WHERE id = ?", [id]).map_err(|x| Fail::new(500, "PLAY500", x.to_string()))?;
    for mut c in custom_core_rows(app) {
        if let Some(i) = c.consoles.iter().position(|x| x == id) {
            c.consoles.remove(i);
            if let Err(e) = save_custom_core(app, &mut c) {
                tracing::warn!(cat = "games", err = %e.message, "updating a core's consoles");
            }
        }
    }
    let mut prefs = preferred_cores(app);
    if prefs.remove(id).is_some() {
        let _ = app.set_config(SETTING_CORES, Some(&prefs));
    }
    publish_custom_consoles(app);
    audit_core(host, who, "console-removed", "", id).await;
    Ok((200, json!({"ok": true})))
}

// ---- the handlers ----

/// The code of a refusal that the person's password lifts.
pub const NEEDS_PASSWORD: &str = "confirm-password";

/// These routes say `x-witty-confirm`: the host checks a password given with the call, and says here only that it was
/// right. A call without one is let through to the module, which has to refuse it.
fn password_given(cx: &Cx) -> Result<(), Fail> {
    if cx.confirmed() { Ok(()) } else { Err(Fail::new(403, NEEDS_PASSWORD, "This takes your password.")) }
}

async fn custom_get(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_get(&app, cx.host(), &who).await.map(|(s, v)| (s, drop_false_lock(v)))))
}

async fn custom_enable(State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    // Only turning it on takes the password: turning it off just makes things safer.
    let on = serde_json::from_slice::<EnableBody>(&raw).is_ok_and(|b| b.enabled);
    if on && let Err(f) = password_given(&cx) {
        return Ok(done(Err(f)));
    }
    Ok(done(do_enable(&app, cx.host(), &who, &raw).await))
}

async fn stage_upload(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    if let Err(f) = password_given(&cx) {
        return Ok(done(Err(f)));
    }
    let r = do_stage_upload(
        &app,
        cx.host(),
        &who,
        first(&q, "name").unwrap_or(""),
        first(&q, "replaces").unwrap_or(""),
        first(&q, "sha256").unwrap_or(""),
        raw,
    )
    .await;
    Ok(done(r))
}

async fn stage_url(State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    if let Err(f) = password_given(&cx) {
        return Ok(done(Err(f)));
    }
    Ok(done(do_stage_url(&app, cx.host(), &who, &raw).await))
}

async fn stage_placed(State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    if let Err(f) = password_given(&cx) {
        return Ok(done(Err(f)));
    }
    Ok(done(do_stage_placed(&app, cx.host(), &who, &raw).await))
}

async fn stage_approve(State(app): AppState, cx: Cx, Path(token): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_approve(&app, cx.host(), &who, &token, &raw).await))
}

async fn stage_cancel(State(app): AppState, cx: Cx, Path(token): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_stage_cancel(&app, &who, &token)))
}

async fn core_put(State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_core_put(&app, cx.host(), &who, &id, &raw).await))
}

async fn core_delete(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_core_delete(&app, cx.host(), &who, &id).await))
}

async fn core_reapprove(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    if let Err(f) = password_given(&cx) {
        return Ok(done(Err(f)));
    }
    Ok(done(do_reapprove(&app, cx.host(), &who, &id).await))
}

async fn core_rollback(State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    if let Err(f) = password_given(&cx) {
        return Ok(done(Err(f)));
    }
    Ok(done(do_rollback(&app, cx.host(), &who, &id, &raw).await))
}

async fn core_files(
    State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    raw: Bytes,
) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    if let Err(f) = password_given(&cx) {
        return Ok(done(Err(f)));
    }
    Ok(done(do_files(&app, cx.host(), &who, &id, first(&q, "name").unwrap_or(""), raw).await))
}

async fn console_post(State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_console_post(&app, cx.host(), &who, &raw).await))
}

async fn console_put(State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_console_put(&app, cx.host(), &who, &id, &raw).await))
}

async fn console_delete(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_console_delete(&app, cx.host(), &who, &id).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::{CONSOLES_TURN, check_custom_core, custom_cores_on_cached, custom_for, suggest_consoles};
    use crate::engine::coretest::{Games, game, test_app};
    use crate::testhost::serve;
    use sha2::{Digest, Sha256};
    use std::sync::Arc;
    use std::time::Duration;

    fn admin() -> Who {
        Who { id: 1, admin: true, profile: "adult".into(), ..Default::default() }
    }

    fn other() -> Who {
        Who { id: 2, ..Default::default() }
    }

    fn sha256_hex(b: &[u8]) -> String {
        Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
    }

    /// An app over `dir` with custom cores allowed (or not) by the machine, and locked (or not).
    fn app_with(dir: &FsPath, allowed: bool, locked: bool) -> App {
        let mut app = test_app(dir);
        app.options.native_allowed = Some(allowed);
        app.options.custom_locked = Some(locked);
        app
    }

    async fn turn_on(app: &App, host: &HostClient) {
        let (s, _) = do_enable(app, host, &admin(), br#"{"enabled":true}"#).await.unwrap();
        assert_eq!(s, 200);
        assert!(custom_cores_on(app, host).await);
    }

    /// Where no wall is whole, custom cores stay off, whatever the machine and the password say.
    #[tokio::test]
    async fn custom_cores_need_a_whole_wall() {
        let _turn = CONSOLES_TURN.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), true, false);
        app.options.sandboxed = None;
        let (_server, host) = serve(Games::of(vec![])).await;
        let no = do_enable(&app, &host, &admin(), br#"{"enabled":true}"#).await.unwrap_err();
        assert_eq!(no.status, 403, "{no:?}");
        assert!(!custom_cores_on(&app, &host).await);
        assert!(!custom_cores_on_cached(&app));
    }

    /// An app as a server runs it (nothing stands in for the rooms), with a core approved and the
    /// administrator's switch on.
    fn served(dir: &FsPath, allowed: bool, locked: bool) -> App {
        let mut app = app_with(dir, allowed, locked);
        (app.options.sandboxed, app.options.rooms) = (None, None);
        app.set_config(SETTING_CUSTOM_CORES, Some(&true)).unwrap();
        let file = b"a core";
        let mut c = CustomCore { id: "mycore".into(), name: "My Core".into(), sha256: sha256_hex(file), ..Default::default() };
        c.consoles = vec!["nes".into()];
        let p = app.engine().unwrap().custom.store.core_path(&c.id, &c.sha256);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, file).unwrap();
        save_custom_core(&app, &mut c).unwrap();
        app
    }

    fn rooms_answer(app: &App, host: &HostClient, said: Option<Result<(), String>>) {
        let data = app.dir.clone().unwrap();
        let r = app.host_rooms.get_or_init(|| Arc::new(crate::rooms::HostRooms::new(host.clone(), data)));
        if let Some(said) = said {
            r.answered(said);
        }
    }

    fn listed(app: &App) -> bool {
        app.engine().unwrap().cores.list().iter().any(|k| k.id == "mycore")
    }

    async fn on(app: &App, host: &HostClient) -> bool {
        let all = [custom_cores_on(app, host).await, custom_cores_on_cached(app), listed(app), custom_for(app, "nes")];
        assert!(all.iter().all(|x| *x == all[0]), "the answers differ: {all:?}");
        all[0]
    }

    #[tokio::test]
    async fn custom_cores_are_on_only_when_everything_says_so() {
        let _turn = CONSOLES_TURN.lock().await;
        let (_d, host) = serve(Games::of(vec![])).await;
        let dir = tempfile::tempdir().unwrap();
        let app = served(dir.path(), true, false);
        assert!(!on(&app, &host).await, "no rooms");
        rooms_answer(&app, &host, None);
        assert!(!on(&app, &host).await, "no answer yet");
        rooms_answer(&app, &host, Some(Err("not here".into())));
        assert!(!on(&app, &host).await, "an error");
        rooms_answer(&app, &host, Some(Ok(())));
        assert!(on(&app, &host).await, "everything said");
        app.set_config(SETTING_CUSTOM_CORES, Some(&false)).unwrap();
        assert!(!on(&app, &host).await, "switched off");
        for (allowed, locked) in [(false, false), (true, true)] {
            let dir = tempfile::tempdir().unwrap();
            let app = served(dir.path(), allowed, locked);
            rooms_answer(&app, &host, Some(Ok(())));
            assert!(!on(&app, &host).await, "allowed {allowed}, locked {locked}");
        }
    }

    #[tokio::test]
    async fn no_answer_about_permission_is_a_no() {
        let _turn = CONSOLES_TURN.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_with(dir.path(), true, false);
        app.options.native_allowed = None;
        let e = app.engine().unwrap();
        let earlier = std::time::Instant::now().checked_sub(Duration::from_secs(61)).unwrap();
        *e.machine.lock().unwrap() = Some((earlier, true));
        let (_d, host) = serve(crate::testhost::Bare).await;
        app.set_config(SETTING_CUSTOM_CORES, Some(&true)).unwrap();
        assert!(!custom_cores_on(&app, &host).await);
        assert!(!custom_cores_on_cached(&app), "what it said before is kept");
    }

    /// Neither a test load nor a game starts where the server's closed rooms aren't what's used.
    #[tokio::test]
    async fn a_custom_core_starts_only_in_a_closed_room() {
        let _turn = CONSOLES_TURN.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let (_d, host) = serve(Games::of(vec![])).await;
        let mut app = app_with(dir.path(), true, false);
        turn_on(&app, &host).await;
        let file = b"a core";
        let mut c = CustomCore { id: "mycore".into(), name: "My Core".into(), sha256: sha256_hex(file), ..Default::default() };
        c.consoles = vec!["nes".into()];
        let p = app.engine().unwrap().custom.store.core_path(&c.id, &c.sha256);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, file).unwrap();
        save_custom_core(&app, &mut c).unwrap();
        let core = app.engine().unwrap().cores.list().into_iter().find(|k| k.id == "mycore").unwrap();
        check_custom_core(&app, &host, &core).await.expect("walled in");
        // Something else to run things in, and no word from the server.
        app.options.sandboxed = None;
        assert!(app.rooms().is_some());
        assert!(check_custom_core(&app, &host, &core).await.unwrap_err().contains("off"));
        let no = test_load(&app, &p, &dir.path().join("work")).await.unwrap_err();
        assert!(no.reason.contains("closed room"), "{}", no.reason);
        assert!(!dir.path().join("work").exists(), "nothing was set up to run it");
    }

    /// A core is a program, and reads any file the server can. Knowing the password is not enough
    /// to turn them on: whoever runs the machine has to allow it, and a lock beats everything.
    #[tokio::test]
    async fn custom_cores_need_the_machines_say() {
        let _turn = CONSOLES_TURN.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let games = Games::of(vec![]);
        let (_d, host) = serve(games.clone()).await;
        let not_allowed = app_with(dir.path(), false, false);
        let e = do_enable(&not_allowed, &host, &admin(), br#"{"enabled":true}"#).await.unwrap_err();
        assert_eq!(e.status, 403, "turned on with the machine's say missing");
        // A setting alone doesn't turn them on.
        not_allowed.set_config(SETTING_CUSTOM_CORES, Some(&true)).unwrap();
        assert!(!custom_cores_on(&not_allowed, &host).await, "a saved setting alone turned them on");
        let (_, v) = do_get(&not_allowed, &host, &admin()).await.unwrap();
        assert_eq!(
            (v["enabled"].clone(), v["canEnable"].clone(), v["needsSwitch"].clone()),
            (json!(false), json!(false), json!(true)),
            "{v}"
        );

        // Allowed on the machine, and turned on in Settings.
        let dir2 = tempfile::tempdir().unwrap();
        let allowed = app_with(dir2.path(), true, false);
        allowed.set_config(SETTING_CUSTOM_CORES, Some(&true)).unwrap();
        assert!(custom_cores_on(&allowed, &host).await);
        assert!(custom_cores_on_cached(&allowed));
        // Turning off takes no more than an administrator.
        let (s, _) = do_enable(&allowed, &host, &admin(), br#"{"enabled":false}"#).await.unwrap();
        assert!(s == 200 && !custom_cores_on(&allowed, &host).await);
        let (s, _) = do_enable(&allowed, &host, &admin(), br#"{"enabled":true}"#).await.unwrap();
        assert!(s == 200 && custom_cores_on(&allowed, &host).await);
        assert!(games.audited("turned-on") && games.audited("turned-off"));

        // A lock beats everything.
        let dir3 = tempfile::tempdir().unwrap();
        let locked = app_with(dir3.path(), true, true);
        locked.set_config(SETTING_CUSTOM_CORES, Some(&true)).unwrap();
        assert!(!custom_cores_on(&locked, &host).await);
        assert_eq!(do_enable(&locked, &host, &admin(), br#"{"enabled":true}"#).await.unwrap_err().status, 403, "locked, turned on");
        assert_eq!(do_enable(&locked, &host, &other(), br#"{"enabled":false}"#).await.unwrap_err().status, 403, "not an administrator");
    }

    /// Only adult administrators, only while it's on. A file fetched from an address is fetched from
    /// the internet only.
    #[tokio::test]
    async fn custom_routes_refuse() {
        let _turn = CONSOLES_TURN.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let (_d, host) = serve(Games::of(vec![])).await;
        let app = app_with(dir.path(), true, false);
        assert_eq!(do_get(&app, &host, &other()).await.unwrap_err().status, 403);
        assert_eq!(do_stage_url(&app, &host, &other(), b"{}").await.unwrap_err().status, 403);
        assert_eq!(do_console_post(&app, &host, &other(), b"{}").await.unwrap_err().status, 403);
        assert_eq!(do_console_post(&app, &host, &admin(), b"{}").await.unwrap_err().status, 409, "while it's off");
        turn_on(&app, &host).await;
        let kid = Who { profile: "kids".into(), ..admin() };
        assert_eq!(do_console_post(&app, &host, &kid, b"{}").await.unwrap_err().status, 403, "a kids profile");
        for u in ["http://127.0.0.1/core.zip", "https://192.168.1.2/core.zip", "file:///etc/passwd"] {
            let e = do_stage_url(&app, &host, &admin(), json!({"url": u}).to_string().as_bytes()).await.unwrap_err();
            assert_eq!(e.status, 422, "{u}: {}", e.message);
        }
        assert_eq!(
            do_stage_placed(&app, &host, &admin(), br#"{"key":"../../etc/passwd"}"#).await.unwrap_err().status,
            422,
            "a placed file nobody listed"
        );
        // Bytes that aren't a core are turned away, and it's written down.
        let games = Games::of(vec![]);
        let (_d2, host2) = serve(games.clone()).await;
        let e = do_stage_upload(&app, &host2, &admin(), "core.so", "", "", Bytes::from_static(b"not a core at all")).await.unwrap_err();
        assert_eq!(e.status, 422, "{}", e.message);
        assert!(games.audited("add-refused"));
        assert_eq!(do_stage_upload(&app, &host, &admin(), "core.so", "", "", Bytes::new()).await.unwrap_err().status, 400);
        assert_eq!(do_stage_cancel(&app, &admin(), "nope").unwrap_err().status, 404, "cancelling nothing");
        assert_eq!(
            do_approve(&app, &host, &admin(), "nope", br#"{"acknowledged":true}"#).await.unwrap_err().status,
            404,
            "approving nothing"
        );
        assert_eq!(do_core_put(&app, &host, &admin(), "nope", b"{}").await.unwrap_err().status, 404, "a core that isn't here");
    }

    /// An approved core is listed under its consoles, plays only where it was assigned, and is read
    /// in full before every game: a file that has changed doesn't start, and is written down.
    #[tokio::test]
    async fn an_approved_core_is_checked_every_time() {
        let _turn = CONSOLES_TURN.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let games = Games::of(vec![]);
        let (_d, host) = serve(games.clone()).await;
        let app = app_with(dir.path(), true, false);
        turn_on(&app, &host).await;
        let e = app.engine().unwrap();
        let file = b"a core, as approved";
        let sum = sha256_hex(file);
        let p = e.custom.store.core_path("mycore", &sum);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, file).unwrap();
        let mut c = CustomCore {
            id: "mycore".into(),
            name: "My Core".into(),
            sha256: sum.clone(),
            size: file.len() as i64,
            consoles: vec!["nes".into()],
            added_at: 1,
            ..Default::default()
        };
        save_custom_core(&app, &mut c).unwrap();
        let got = e.cores.list().into_iter().find(|k| k.id == "mycore").expect("listed");
        assert!(got.source == wittyplay_cores::SOURCE_CUSTOM && got.path == p, "{got:?}");
        assert!(custom_for(&app, "nes") && !custom_for(&app, "snes"), "assigned where it was assigned");
        check_custom_core(&app, &host, &got).await.expect("as approved");
        // Changing its settings needs no password; its consoles must exist.
        assert_eq!(do_core_put(&app, &host, &admin(), "mycore", br#"{"consoles":["made-up"]}"#).await.unwrap_err().status, 400);
        let (s, _) = do_core_put(&app, &host, &admin(), "mycore", br#"{"consoles":["nes","snes"],"defaultFor":["snes"]}"#).await.unwrap();
        assert_eq!(s, 200);
        let snes = by_id("snes").unwrap();
        assert_eq!(preferred_cores(&app).get("snes").map(String::as_str), Some("mycore"));
        assert_eq!(crate::decide::preferred_core(&app, &snes, 0), "mycore", "the default for SNES");
        // What the settings page shows.
        let (_, v) = do_get(&app, &host, &admin()).await.unwrap();
        assert!(v["enabled"] == true && v["cores"].as_array().unwrap().len() == 1, "{v}");
        assert_eq!(v["cores"][0]["state"]["state"], "ok");
        assert_eq!(v["cores"][0]["defaultFor"], json!(["snes"]));
        assert!(!v["padChoices"].as_array().unwrap().is_empty());
        // Swapped on disk: it won't start, and that's written down.
        std::fs::write(&p, b"something else").unwrap();
        let err = check_custom_core(&app, &host, &got).await.unwrap_err();
        assert!(err.contains("changed since it was approved"), "{err}");
        assert!(games.audited("file-changed"), "the change wasn't written down");
        // Going back, taking the change, adding files: checked.
        assert_eq!(
            do_rollback(&app, &host, &admin(), "mycore", br#"{"sha256":"../x"}"#).await.unwrap_err().status,
            400,
            "rolling back to a path"
        );
        let never = json!({"sha256": "a".repeat(64)}).to_string();
        assert_eq!(do_rollback(&app, &host, &admin(), "mycore", never.as_bytes()).await.unwrap_err().status, 404, "a version never kept");
        // Taking the change test-loads it again, which needs the runner (missing here).
        let e422 = do_reapprove(&app, &host, &admin(), "mycore").await.unwrap_err();
        assert!(e422.status == 422 && games.audited("reapprove-failed"), "{} {}", e422.status, e422.message);
        assert_eq!(do_files(&app, &host, &admin(), "mycore", "x.info", Bytes::new()).await.unwrap_err().status, 400, "no file");
        // Off, it isn't listed, and nothing it was assigned to lifts.
        app.set_config(SETTING_CUSTOM_CORES, Some(&false)).unwrap();
        assert!(e.cores.list().iter().all(|k| k.id != "mycore") && !custom_for(&app, "nes"), "listed while custom cores are off");
        // Taking it away works while they're off.
        let (s, _) = do_core_delete(&app, &host, &admin(), "mycore").await.unwrap();
        assert_eq!(s, 200);
        assert!(custom_core_row(&app, "mycore").is_none() && !preferred_cores(&app).contains_key("snes"), "still there");
        assert!(!p.exists(), "its file is gone");
    }

    /// Custom consoles: data, not code. A library holding games for one keeps it from being taken
    /// away.
    #[tokio::test]
    async fn custom_consoles() {
        let _turn = CONSOLES_TURN.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let (_d, host) = serve(Games::of(vec![])).await;
        let app = app_with(dir.path(), true, false);
        turn_on(&app, &host).await;
        let games = Games::of(vec![]);
        let (_d2, host2) = serve(games.clone()).await;
        let body = br#"{"name":"Fantasy Box","short":"FBox","extensions":[".fbx"],"padLike":"snes"}"#;
        let (s, c) = do_console_post(&app, &host2, &admin(), body).await.unwrap();
        let id = c["id"].as_str().unwrap().to_string();
        assert!(s == 201 && is_custom_console(&id), "{c}");
        assert!(by_id(&id).is_some() && games.audited("console-added"), "the table doesn't know it");
        let bad = br#"{"name":"Fantasy Box 2","short":"FBox","extensions":[".fbx"],"cores":["no_such_core"]}"#;
        assert_eq!(do_console_put(&app, &host2, &admin(), &id, bad).await.unwrap_err().status, 400, "a core nobody has heard of");
        let ok = br#"{"name":"Fantasy Box 2","short":"FBox","extensions":[".fbx"]}"#;
        let (s, _) = do_console_put(&app, &host2, &admin(), &id, ok).await.unwrap();
        assert!(s == 200 && by_id(&id).unwrap().name == "Fantasy Box 2", "changing it");
        // Four games in a library, and the page says so.
        let held = Games::of((1..=4).map(|n| game(n, 3, &id)).collect());
        let (_d3, host3) = serve(held).await;
        let (_, v) = do_get(&app, &host3, &admin()).await.unwrap();
        let listed = v["consoles"].as_array().unwrap().iter().find(|c| c["id"] == id.as_str()).cloned().unwrap();
        assert_eq!((listed["games"].clone(), listed["libraries"].clone()), (json!(4), json!(1)), "{listed}");
        assert_eq!(do_console_delete(&app, &host3, &admin(), &id).await.unwrap_err().status, 409, "with a library holding games for it");
        let (s, _) = do_console_delete(&app, &host2, &admin(), &id).await.unwrap();
        assert!(s == 200 && by_id(&id).is_none(), "taken away");
        assert_eq!(do_console_delete(&app, &host2, &admin(), "nes").await.unwrap_err().status, 404, "a console from the table");
    }

    /// What a licence claim says, and where it came from.
    #[test]
    fn licence_claims() {
        let info = Info { license: "MIT".into(), ..Info::default() };
        assert_eq!(core_license("mycore", "mycore_libretro.so", "", Some(&info), ""), ("MIT".into(), "info".into(), false));
        assert_eq!(core_license("mycore", "mycore_libretro.so", "", Some(&info), "GPL-3.0").1, "admin", "what was typed wins");
        let (l, s, nc) = core_license("mycore", "x.so", "Snes9x", None, "");
        assert!(nc && s == "table" && l == "Non-commercial", "{l} {s} {nc}");
        assert_eq!(sentence("a thing happened"), "A thing happened.");
        assert_eq!(sentence("Why?"), "Why?");
        assert_eq!(sentence(""), "");
    }

    /// The consoles a core's file types point to.
    #[test]
    fn consoles_from_file_types() {
        assert!(suggest_consoles(&["nes".to_string()], false).contains(&"nes".to_string()));
        assert!(suggest_consoles(&["zzz-nothing".to_string()], false).is_empty());
    }
}
