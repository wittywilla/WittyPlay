// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Standalone emulators: the administrator's pages (turning them on, installing them, adding one by hand) and the
//! person's (their own settings for each, and the games running) (Go's rpc/docker.go `Routes` and the serve
//! functions of rpc/docker*.go, api/docker_routes.go). The work is [`crate::play::docker`].

use super::AppState;
use crate::app::App;
use crate::play::docker::{Docker, NO_EMULATOR, catalog::InstallError, lock};
use crate::play::game::caller;
use crate::web::{Done, Fail, Who, body, done, first};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use witty::Cx;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Query, Response, Router, get, post};
use wittyplay_docker::{BACKENDS, Settings, schema};
use wittyplay_emulators::settings::{SCOPE_ADMIN, SCOPE_GAME, SCOPE_USER};
use wittyplay_emulators::{Error as EmuError, Own, Values, check_own, clean_values, effective, offered, own_list, save_own, set_own};
use wittyplay_stream::Hello;
use wittyplay_stream::connect::MAX_OFFER_SIZE;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/docker/status", get(status))
        .route("/docker/diagnostics", get(diagnostics))
        .route("/docker/settings", get(get_settings).put(put_settings))
        .route("/docker/emulators", get(list_emulators))
        .route("/docker/installed", get(list_installed))
        .route("/docker/emulators/{id}/install", get(get_install).post(install).delete(cancel_install))
        .route("/docker/emulators/{id}", witty::web::delete(uninstall))
        .route("/docker/emulators/{id}/settings", get(get_emulator_settings).put(put_emulator_settings))
        .route("/docker/emulators/{id}/manual", get(get_manual).post(add_manual))
        .route("/docker/own", get(get_own).put(put_own))
        .route("/docker/sessions", get(list_sessions))
        .route("/docker/sessions/{sid}", witty::web::delete(stop_session))
        .route("/docker/sessions/{sid}/connect", post(connect_session))
        .route("/docker/sessions/{sid}/pause", post(pause_session))
        .route("/docker/sessions/{sid}/resume", post(resume_session))
}

fn only_admin(who: &Who) -> Result<(), Fail> {
    if who.admin { Ok(()) } else { Err(Fail::new(403, "admin-only", "only an administrator can do that")) }
}

/// The backend, with the server's BIOS folder noted.
pub fn docker_for(app: &App, who_dir: &str) -> Result<Arc<Docker>, Fail> {
    let d = app.play.docker(app)?;
    d.note_system_dir(who_dir);
    Ok(d)
}

/// The server's BIOS folder, which this module can't ask for: it's `<data>/bios` here until the server says
/// otherwise (see the port notes).
pub fn system_dir(app: &App) -> String {
    app.data_dir().map(|d| d.join("bios").to_string_lossy().into_owned()).unwrap_or_default()
}

fn dock(app: &App) -> Result<Arc<Docker>, Fail> {
    docker_for(app, &system_dir(app))
}

fn word(code: &'static str, status: u16, text: impl Into<String>) -> Fail {
    Fail::new(status, code, text)
}

fn emulator(id: &str) -> Result<wittyplay_emulators::Emulator, Fail> {
    wittyplay_emulators::find(id).ok_or_else(|| word("no-emulator", 404, NO_EMULATOR))
}

// ---------------------------------------------------------------- what the backend says about itself

/// GET /docker/status.
pub async fn do_status(app: &App, who: &Who) -> Done {
    only_admin(who)?;
    Ok((200, dock(app)?.status().await))
}

/// GET /docker/diagnostics.
pub async fn do_diagnostics(app: &App, who: &Who) -> Done {
    only_admin(who)?;
    Ok((200, dock(app)?.diagnostics_json().await))
}

fn emulator_choices() -> Vec<wittyplay_docker::Choice> {
    match wittyplay_emulators::builtin() {
        Ok(m) => m.emulators.iter().map(|e| wittyplay_docker::Choice { value: e.id.clone(), label: e.name.clone() }).collect(),
        Err(_) => Vec::new(),
    }
}

/// GET /docker/settings.
pub fn do_get_settings(app: &App, who: &Who) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    Ok((200, json!({"settings": d.settings(), "schema": schema(&emulator_choices()), "backends": BACKENDS})))
}

/// The keys the settings file has, for refusing one that has others.
const SETTING_KEYS: [&str; 15] = [
    "docker.enabled",
    "docker.runtime",
    "docker.backend",
    "docker.network",
    "docker.internal",
    "docker.publishLoopback",
    "docker.maxContainers",
    "docker.memoryMB",
    "docker.cpus",
    "docker.pids",
    "docker.idleMinutes",
    "docker.maxHours",
    "docker.gpu",
    "docker.images",
    "docker.hostPaths",
];

fn changed_keys(old: &Settings, now: &Settings) -> Vec<String> {
    let (a, b) = (serde_json::to_value(old).unwrap_or_default(), serde_json::to_value(now).unwrap_or_default());
    let (a, b) = (a.as_object().cloned().unwrap_or_default(), b.as_object().cloned().unwrap_or_default());
    let mut out: Vec<String> = b.iter().filter(|(k, v)| a.get(*k) != Some(v)).map(|(k, _)| k.clone()).collect();
    out.extend(a.keys().filter(|k| !b.contains_key(*k)).cloned());
    out.sort();
    out
}

/// PUT /docker/settings.
pub async fn do_put_settings(app: &App, who: &Who, raw: &[u8]) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    let unreadable = |e: String| word("bad-settings", 400, format!("the settings are unreadable: {e}"));
    if raw.len() > 64 << 10 {
        return Err(unreadable("too large".into()));
    }
    let v: Value = serde_json::from_slice(raw).map_err(|e| unreadable(e.to_string()))?;
    let Some(obj) = v.as_object() else { return Err(unreadable("not an object".into())) };
    if let Some(k) = obj.keys().find(|k| !SETTING_KEYS.contains(&k.as_str())) {
        return Err(unreadable(format!("unknown field {k:?}")));
    }
    let s: Settings = serde_json::from_value(v).map_err(|e| unreadable(e.to_string()))?;
    let s = s.clean().map_err(|e| word("bad-settings", 400, e.to_string()))?;
    let old = d.settings();
    if (old.runtime != s.runtime || !s.enabled) && d.count() > 0 {
        return Err(word("in-use", 409, "someone is playing; stop their game before turning emulators off or changing where they run"));
    }
    if let Some(p) = d.settings_path() {
        s.save(&p).map_err(|e| {
            tracing::warn!(cat = "emulators", err = %e, "docker: the settings couldn't be saved");
            word("failed", 500, e.to_string())
        })?;
    }
    tracing::debug!(cat = "emulators", topic = "settings", keys = %changed_keys(&old, &s).join(","), enabled = s.enabled, runtime = %s.runtime, "settings saved");
    {
        let mut g = lock(&d.st);
        g.settings = s.clone();
        if g.lc.as_ref().is_some_and(|l| l.count() == 0) {
            g.lc = None; // the next start makes one with the new limits
        }
    }
    if s.enabled {
        // Turning it on is when what an earlier run left behind can first be found.
        let d2 = d.clone();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(60), async {
                if let Ok((rt, _)) = d2.runtime().await {
                    let (_, err) = d2.lifecycle(&rt).sweep_orphans().await;
                    if let Some(e) = err {
                        tracing::warn!(cat = "emulators", err = %e, "docker: removing containers left from before");
                    }
                }
            })
            .await;
        });
    }
    Ok((200, serde_json::to_value(&s).unwrap_or_default()))
}

// ---------------------------------------------------------------- installing

/// GET /docker/emulators.
pub async fn do_list_emulators(app: &App, who: &Who) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    // Ask the runtime what machine it is, so the list says what fits it. Not being there is no reason to hide it.
    let _ = d.runtime().await;
    let list = d.catalog().map_err(|e| word("failed", 500, e))?;
    Ok((200, serde_json::to_value(list).unwrap_or_default()))
}

/// GET /docker/installed.
pub fn do_list_installed(app: &App, who: &Who) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    let mut out: Vec<crate::play::docker::catalog::InstalledJson> = Vec::new();
    if let Some(i) = &d.inst {
        out = i.list().map_err(|e| word("failed", 500, e.to_string()))?.iter().map(Into::into).collect();
    }
    Ok((200, serde_json::to_value(out).unwrap_or_default()))
}

/// POST /docker/emulators/{id}/install: an emulator is someone else's program under its own licence. The page shows
/// that licence and sends its name back; an install that doesn't name it wasn't shown it.
pub async fn do_install(app: &App, who: &Who, id: &str, raw: &[u8]) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    let e = emulator(id)?;
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        license: String,
    }
    let b: B = serde_json::from_slice(&raw[..raw.len().min(4 << 10)]).unwrap_or_default();
    if b.license != e.license {
        let sent: String = b.license.chars().take(80).collect();
        tracing::warn!(cat = "emulators", emulator = id, licence = %e.license, sent = %sent, "an emulator's licence wasn't the one shown");
        return Err(word(
            "license",
            400,
            format!("{} is under its own licence, {}. Confirm you've seen it to install.", e.name, e.license),
        ));
    }
    tracing::info!(cat = "emulators", emulator = id, licence = %e.license, by = who.id, audit = "yes", "emulator licence accepted");
    // Know which machine the download is for before choosing it.
    let _ = d.runtime().await;
    match d.install(id) {
        Ok(j) => Ok((202, serde_json::to_value(j).unwrap_or_default())),
        Err(InstallError::Off) => Err(word("docker-off", 409, crate::play::docker::OFF)),
        Err(InstallError::NoEmulator) => Err(word("no-emulator", 404, NO_EMULATOR)),
        Err(InstallError::Emulators(EmuError::Manual)) => Err(word("manual", 409, EmuError::Manual.to_string())),
        Err(InstallError::Emulators(EmuError::Busy)) => Err(word("busy", 409, EmuError::Busy.to_string())),
        Err(e) => Err(word("failed", 500, e.to_string())),
    }
}

fn no_job() -> Fail {
    word("no-job", 404, "nothing is being installed by that name")
}

/// GET /docker/emulators/{id}/install.
pub fn do_get_install(app: &App, who: &Who, id: &str) -> Done {
    only_admin(who)?;
    let j = dock(app)?.job(id).ok_or_else(no_job)?;
    Ok((200, serde_json::to_value(j).unwrap_or_default()))
}

/// DELETE /docker/emulators/{id}/install.
pub fn do_cancel_install(app: &App, who: &Who, id: &str) -> Done {
    only_admin(who)?;
    if dock(app)?.cancel_install(id) { Ok((204, Value::Null)) } else { Err(no_job()) }
}

/// DELETE /docker/emulators/{id}.
pub fn do_uninstall(app: &App, who: &Who, id: &str) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    let not_installed = || word("not-installed", 404, EmuError::NotInstalled.to_string());
    let Some(inst) = &d.inst else { return Err(not_installed()) };
    if lock(&d.st).sessions.values().any(|s| s.emulator == id) {
        return Err(word("in-use", 409, "someone is playing with that emulator; stop the game first"));
    }
    match inst.uninstall(id) {
        Err(EmuError::NotInstalled) => Err(not_installed()),
        Err(EmuError::Busy) => Err(word("busy", 409, EmuError::Busy.to_string())),
        Err(e) => {
            tracing::warn!(cat = "emulators", emulator = id, err = %e, "an emulator couldn't be uninstalled");
            Err(word("failed", 400, e.to_string()))
        }
        Ok(()) => {
            tracing::info!(cat = "emulators", emulator = id, by = who.id, audit = "yes", "emulator uninstalled");
            Ok((204, Value::Null))
        }
    }
}

// ---------------------------------------------------------------- an emulator's settings

fn emulator_settings(d: &Docker, e: &wittyplay_emulators::Emulator, user: i64, game: i64, admin: bool) -> Value {
    let schema = offered(&d.person_schema(e, user));
    let (a, u, g) = d.store.layers(&e.id, user, game);
    let eff = effective(&schema, &a, &u, &g);
    json!({"emulator": e.id, "name": e.name, "schema": schema, "admin": a, "user": u, "game": g, "effective": eff, "canAdmin": admin})
}

/// GET /docker/emulators/{id}/settings?game=.
pub fn do_get_emulator_settings(app: &App, who: &Who, id: &str, game: Option<&str>) -> Done {
    let d = dock(app)?;
    let e = emulator(id)?;
    let game = game.and_then(|g| g.parse::<i64>().ok()).unwrap_or(0).max(0);
    Ok((200, emulator_settings(&d, &e, who.id, game, who.admin)))
}

/// PUT /docker/emulators/{id}/settings.
pub fn do_put_emulator_settings(app: &App, who: &Who, id: &str, raw: &[u8]) -> Done {
    let d = dock(app)?;
    let e = emulator(id)?;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct B {
        #[serde(default)]
        scope: String,
        #[serde(default)]
        game: i64,
        #[serde(default)]
        values: Values,
    }
    let bad = |t: &str| word("bad-setting", 400, t);
    if raw.len() > 64 << 10 {
        return Err(bad("the settings are unreadable"));
    }
    let mut b: B = serde_json::from_slice(raw).map_err(|_| bad("the settings are unreadable"))?;
    match b.scope.as_str() {
        SCOPE_ADMIN if !who.admin => return Err(word("admin-only", 403, "only an administrator can change settings for everyone")),
        SCOPE_ADMIN => {}
        SCOPE_USER => b.game = 0,
        SCOPE_GAME if b.game <= 0 => return Err(bad("which game?")),
        SCOPE_GAME => {}
        _ => return Err(bad("scope is admin, user or game")),
    }
    let schema = d.person_schema(&e, who.id);
    let vals = match clean_values(&schema, &b.scope, &b.values) {
        Err(EmuError::Scope { label }) => return Err(word("admin-only", 403, EmuError::Scope { label }.to_string())),
        Err(err) => return Err(bad(&err.to_string())),
        Ok(v) => v,
    };
    // The keys reach a command line inside the sandbox: they must be names of keys.
    if wittyplay_inputagent::parse_keys(&crate::play::docker::keys_json(&vals)).is_err_and(|_| true) {
        let why = wittyplay_inputagent::parse_keys(&crate::play::docker::keys_json(&vals)).err().map(|e| e.to_string()).unwrap_or_default();
        return Err(bad(&why));
    }
    d.store.set(&e.id, &b.scope, who.id, b.game, &vals).map_err(|err| bad(&err.to_string()))?;
    let keys: Vec<&String> = vals.keys().collect(); // the names of what was set, never the values
    tracing::debug!(cat = "emulators", topic = "settings", emulator = %e.id, scope = %b.scope, game = b.game, keys = ?keys, "settings saved");
    Ok((200, emulator_settings(&d, &e, who.id, b.game, who.admin)))
}

// ---------------------------------------------------------------- an emulator added by hand

fn manual_view(d: &Docker, e: &wittyplay_emulators::Emulator) -> Value {
    let goos = d.platform().0;
    let Some(m) = &e.manual else { return Value::Null };
    let drop = d.drop_folder(&e.id);
    let mut v = json!({
        "download": m.download,
        "programs": m.programs.get(&goos).cloned().unwrap_or_default(),
        "system": goos,
    });
    if !m.notes.is_empty() {
        v["notes"] = json!(m.notes);
    }
    if let Some(p) = &drop {
        v["dropFolder"] = json!(p.to_string_lossy());
    }
    if let Some(i) = &d.inst {
        v["file"] = json!(i.manual_file().to_string_lossy());
        if let Some(inst) = i.get(&e.id) {
            v["installed"] = serde_json::to_value(inst).unwrap_or_default();
        }
    }
    if let Some(id) = wittyplay_emulators::detect(e, drop.as_deref(), &goos) {
        v["detected"] = serde_json::to_value(id).unwrap_or_default();
    }
    v
}

fn manual_emulator(id: &str) -> Result<wittyplay_emulators::Emulator, Fail> {
    wittyplay_emulators::find(id)
        .filter(|e| e.manual.is_some())
        .ok_or_else(|| word("no-emulator", 404, "No emulator by that name is added by hand."))
}

/// GET /docker/emulators/{id}/manual.
pub fn do_get_manual(app: &App, who: &Who, id: &str) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    let e = manual_emulator(id)?;
    Ok((200, manual_view(&d, &e)))
}

/// POST /docker/emulators/{id}/manual.
pub fn do_add_manual(app: &App, who: &Who, id: &str, raw: &[u8]) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    let e = manual_emulator(id)?;
    let Some(inst) = &d.inst else { return Err(word("no-data", 409, "This module has no folder of its own to keep it in.")) };
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        program: String,
    }
    let b: B = if raw.len() > 8 << 10 { Err(()) } else { serde_json::from_slice(raw).map_err(|_| ()) }
        .map_err(|()| word("bad-request", 400, "That isn't a program's path."))?;
    let goos = d.platform().0;
    let drop = d.drop_folder(&e.id);
    let found = if b.program.is_empty() {
        match wittyplay_emulators::detect(&e, drop.as_deref(), &goos) {
            Some(f) => f,
            None => {
                let folder = drop.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                tracing::warn!(cat = "emulators", emulator = %e.id, dir = %folder, why = "not where it's usually installed, nor in the drop folder", "an emulator added by hand wasn't found");
                return Err(word(
                    "not-found",
                    404,
                    format!("{} wasn't found where it's usually installed, or in {}. Give its full path.", e.name, folder),
                ));
            }
        }
    } else {
        wittyplay_emulators::identify_for(&e, std::path::Path::new(&b.program), &goos).map_err(|err| {
            tracing::warn!(cat = "emulators", emulator = %e.id, path = %b.program, why = %err, "a program wasn't recognised as the emulator");
            word("not-it", 400, err.to_string())
        })?
    };
    inst.register_manual(&e, &found).map_err(|err| {
        tracing::warn!(cat = "emulators", emulator = %e.id, path = %found.program.display(), err = %err, "an emulator added by hand couldn't be recorded");
        word("register", 409, err.to_string())
    })?;
    let how = if b.program.is_empty() { "detected" } else { "named" };
    tracing::info!(cat = "emulators", emulator = %e.id, version = %found.version, how = %found.how, found = how, path = %found.program.display(), by = who.id, audit = "yes", "emulator added by hand");
    Ok((200, manual_view(&d, &e)))
}

// ---------------------------------------------------------------- the administrator's own programs

/// GET /docker/own.
pub fn do_get_own(app: &App, who: &Who) -> Done {
    only_admin(who)?;
    dock(app)?;
    Ok((200, json!({"own": own_list(), "max": wittyplay_emulators::MAX_OWN})))
}

/// PUT /docker/own.
pub fn do_put_own(app: &App, who: &Who, raw: &[u8]) -> Done {
    only_admin(who)?;
    let d = dock(app)?;
    let Some(path) = d.own_path() else { return Err(word("no-data", 409, "This module has no folder of its own to keep them in.")) };
    let mut list: Vec<Own> = if raw.len() > 64 << 10 { Err(()) } else { serde_json::from_slice(raw).map_err(|_| ()) }
        .map_err(|()| word("bad-request", 400, "That isn't a list of programs."))?;
    if list.len() > wittyplay_emulators::MAX_OWN {
        return Err(word("too-many", 400, "That's more programs than a server keeps."));
    }
    let mut ids = std::collections::HashSet::new();
    for o in &mut list {
        let name = o.name.clone();
        let checked = check_own(o.clone(), Some(&|c| wittyplay_core::consoles::by_id(c).is_some()))
            .map_err(|e| word("bad-program", 400, format!("{name}: {e}")))?;
        if !ids.insert(checked.id.clone()) {
            return Err(word("duplicate", 400, "Two programs have the same name."));
        }
        *o = checked;
    }
    // One being played can't be taken away under its player.
    for s in lock(&d.st).sessions.values() {
        if wittyplay_emulators::find(&s.emulator).is_some_and(|e| e.own) && !list.iter().any(|o| o.id == s.emulator) {
            return Err(word("in-use", 409, format!("Someone is playing with {}. Stop that game first.", s.name)));
        }
    }
    save_own(&path, &list).map_err(|e| {
        tracing::warn!(cat = "emulators", err = %e, "your own emulator programs couldn't be saved");
        word("save", 500, e.to_string())
    })?;
    set_own(&list);
    let names: Vec<&str> = list.iter().map(|o| o.id.as_str()).collect();
    tracing::info!(cat = "emulators", count = list.len(), ids = %names.join(","), by = who.id, audit = "yes", "own emulator programs saved");
    Ok((200, json!({"own": list, "max": wittyplay_emulators::MAX_OWN})))
}

// ---------------------------------------------------------------- games being played

/// GET /docker/sessions.
pub fn do_list_sessions(app: &App, who: &Who) -> Done {
    let d = dock(app)?;
    let mut rows: Vec<(i64, Value)> = Vec::new();
    for s in lock(&d.st).sessions.values() {
        if s.user_id != who.id && !who.admin {
            continue;
        }
        rows.push((
            s.started,
            json!({
                "id": s.id, "emulator": s.emulator, "name": s.name, "backend": s.backend, "userId": app.person_id(s.user_id),
                "mine": s.user_id == who.id, "itemId": s.item_id, "title": s.title,
                "started": wittyplay_docker::rfc3339::format(s.started),
                "state": if s.c.paused() { "paused" } else { "running" }, "viewers": s.viewers(),
            }),
        ));
    }
    rows.sort_by_key(|(t, _)| *t);
    Ok((200, Value::Array(rows.into_iter().map(|(_, v)| v).collect())))
}

/// Names whose game each session is, for an administrator looking at other people's (`userName`).
/// A list of people the server won't give leaves the names out.
pub async fn with_names(module: &HostClient, done: Done) -> Done {
    let (status, mut v) = done?;
    let others = v.as_array().is_some_and(|a| a.iter().any(|s| s["mine"] == false));
    if others && let Ok(all) = module.list_users().await {
        for s in v.as_array_mut().into_iter().flatten() {
            if let Some(u) = all.users.iter().find(|u| s["userId"] == u.id.as_str()) {
                s["userName"] = json!(u.name);
            }
        }
    }
    Ok((status, v))
}

/// A session that belongs to whoever is asking (or that an administrator may see).
fn own_session(d: &Docker, sid: &str, who: &Who, admin_may: bool) -> Result<Arc<crate::play::docker::launch::Session>, Fail> {
    match d.session(sid) {
        Some(s) if s.user_id == who.id || (admin_may && who.admin) => Ok(s),
        _ => Err(word("no-session", 404, "this game has ended")),
    }
}

/// POST /docker/sessions/{sid}/connect: only the player connects, not an administrator watching someone else's game.
pub async fn do_connect(app: &App, who: &Who, sid: &str, raw: &[u8]) -> Done {
    let d = dock(app)?;
    let s = own_session(&d, sid, who, false)?;
    let Some(relay) = s.relay().cloned() else { return Err(word("kasmvnc", 409, "this game is shown through its desktop")) };
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        hello: Hello,
        offer: String,
    }
    let mut b: B = if raw.len() > MAX_OFFER_SIZE + (64 << 10) { Err(()) } else { serde_json::from_slice(raw).map_err(|_| ()) }
        .map_err(|()| word("bad-hello", 400, "the connection request is unreadable"))?;
    b.hello.reached = String::new(); // the server's word, never the device's: a module's route is not told it
    match relay.connect(b.hello, &b.offer).await {
        Ok(c) => Ok((200, serde_json::to_value(c).unwrap_or_default())),
        Err(e) => {
            let code: &'static str = Box::leak(e.code.clone().into_boxed_str());
            Err(Fail::new(e.status, code, e.text))
        }
    }
}

/// POST /docker/sessions/{sid}/pause and /resume.
pub async fn do_pause(app: &App, who: &Who, sid: &str, pause: bool) -> Done {
    let d = dock(app)?;
    let s = own_session(&d, sid, who, false)?;
    let ended = || word("no-session", 404, "this game has ended");
    let lc = lock(&d.st).lc.clone().ok_or_else(ended)?;
    let r = if pause { lc.pause(&s.id).await } else { lc.resume(&s.id).await };
    match r {
        Err(wittyplay_docker::Error::NoContainer) => Err(ended()),
        Err(e) => Err(word("failed", 500, e.to_string())),
        Ok(()) => Ok((204, Value::Null)),
    }
}

/// DELETE /docker/sessions/{sid}.
pub async fn do_stop_session(app: &App, who: &Who, sid: &str) -> Done {
    let d = dock(app)?;
    let s = own_session(&d, sid, who, true)?;
    match d.stop(&s.id).await {
        Ok(()) | Err(wittyplay_docker::Error::NoContainer) => Ok((204, Value::Null)),
        Err(e) => Err(word("failed", 500, e.to_string())),
    }
}

// ---------------------------------------------------------------- the axum handlers

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

/// An answer with no body for the `204`s.
fn answer(d: Done) -> Response {
    match d {
        Ok((204, _)) => (witty::web::StatusCode::NO_CONTENT, ()).into_response(),
        d => done(d),
    }
}

async fn status(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    answer(do_status(&app, &who).await)
}

async fn diagnostics(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    answer(do_diagnostics(&app, &who).await)
}

async fn get_settings(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    answer(do_get_settings(&app, &who))
}

async fn put_settings(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    answer(do_put_settings(&app, &who, &raw).await)
}

async fn list_emulators(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    answer(do_list_emulators(&app, &who).await)
}

async fn list_installed(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    answer(do_list_installed(&app, &who))
}

async fn install(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    answer(do_install(&app, &who, &id, &raw).await)
}

async fn get_install(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    answer(do_get_install(&app, &who, &id))
}

async fn cancel_install(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    answer(do_cancel_install(&app, &who, &id))
}

async fn uninstall(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    answer(do_uninstall(&app, &who, &id))
}

async fn get_emulator_settings(
    witty::web::State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Response {
    let who = signed_in!(app, cx);
    answer(do_get_emulator_settings(&app, &who, &id, first(&q, "game")))
}

async fn put_emulator_settings(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    answer(do_put_emulator_settings(&app, &who, &id, &raw))
}

async fn get_manual(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    answer(do_get_manual(&app, &who, &id))
}

async fn add_manual(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    answer(do_add_manual(&app, &who, &id, &raw))
}

async fn get_own(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    answer(do_get_own(&app, &who))
}

async fn put_own(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    answer(do_put_own(&app, &who, &raw))
}

async fn list_sessions(witty::web::State(app): AppState, cx: Cx) -> Response {
    let who = signed_in!(app, cx);
    answer(with_names(cx.host_as_module(), do_list_sessions(&app, &who)).await)
}

async fn connect_session(witty::web::State(app): AppState, cx: Cx, Path(sid): Path<String>, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    answer(do_connect(&app, &who, &sid, &raw).await)
}

async fn pause_session(witty::web::State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    answer(do_pause(&app, &who, &sid, true).await)
}

async fn resume_session(witty::web::State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    answer(do_pause(&app, &who, &sid, false).await)
}

async fn stop_session(witty::web::State(app): AppState, cx: Cx, Path(sid): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    answer(do_stop_session(&app, &who, &sid).await)
}

#[allow(unused_imports)]
use body as _body;

#[cfg(test)]
mod name_tests {
    use super::with_names;
    use crate::testhost::serve;
    use serde_json::json;
    use witty::Problem;
    use witty::host::{HostApi, User, Users};

    struct People;

    impl HostApi for People {
        type Ctx = ();
        async fn list_users(&self, (): ()) -> Result<Users, Problem> {
            Ok(Users { users: vec![User { id: "u2".into(), name: "sam".into(), ..Default::default() }] })
        }
    }

    /// An administrator's list names the owner of another person's session, and nobody else's.
    #[tokio::test]
    async fn sessions_say_whose_they_are() {
        let (_h, host) = serve(People).await;
        let rows = json!([{"userId": "u1", "mine": true}, {"userId": "u2", "mine": false}]);
        let (_, v) = with_names(&host, Ok((200, rows))).await.unwrap();
        assert_eq!((v[0].get("userName"), v[1]["userName"].clone()), (None, json!("sam")));
        // Someone who is no administrator has only their own: no list of people is asked for.
        let (_, v) = with_names(&host, Ok((200, json!([{"userId": "u2", "mine": true}])))).await.unwrap();
        assert!(v[0].get("userName").is_none());
    }
}
