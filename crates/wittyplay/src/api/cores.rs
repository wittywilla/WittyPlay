// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Installing and removing cores, and choosing which core plays a console or a game. Every route here is for
//! administrators.

use super::AppState;
use crate::app::App;
use crate::consoles::{CoreNote, core_note_for};
use crate::custom::audit_core;
use crate::decide::{SETTING_CORES, console_lists_core, game_core_choice, pick_core, preferred_cores};
use crate::gameitem::{personal_game, route_game};
use crate::platforms::{
    CoreAlternative, CoreSupport, DRAWS_NONE, PlatformSupport, alternative_core, core_build_for, core_support_for, host_goarch, host_goos,
    no_build_refusal, offered_core_name, only_cores_for, platform_words,
};
use crate::web::{Done, Fail, Who, body, done};
use bytes::Bytes;
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use witty::host::HostClient;
use witty::web::{Path, Response, Router, get};
use witty::{Cx, Problem};
use wittyplay_core::bios::missing_bios;
use wittyplay_core::consoles::{Console, by_id};
use wittyplay_core::traits::traits;
use wittyplay_cores::{Core, SOURCE_CUSTOM, can_download, offered, valid_id};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/gaming", get(gaming))
        .route("/gaming/cores/{id}/install", get(install_progress).post(install))
        .route("/gaming/cores/{id}", witty::web::delete(remove))
        .route("/gaming/unpacked", witty::web::delete(unpacked_clear))
        .route("/gaming/consoles/{console}/core", get(console_core_get).put(console_core_put))
        .route("/gaming/games/{id}/core", get(game_core_get).put(game_core_put))
}

/// A core id as a request may name it.
pub fn core_id_ok(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

// ---- GET /gaming ----

/// The consoles as Settings, Consoles & cores shows them: each with how many games every library
/// holds for it, the BIOS files in place, and what's stopping it from starting if that's a missing
/// BIOS.
pub async fn gaming_consoles(app: &App, host: &HostClient) -> Vec<crate::consoles::ConsoleView> {
    super::starter::ready(app, host).await;
    let mut views = crate::consoles::console_views(app, host).await;
    let Ok(e) = app.engine() else { return views };
    let system = e.system.clone();
    let mut totals: HashMap<String, i64> = HashMap::new();
    if let Ok(libs) = host.list_libraries().await {
        for lib in libs.libraries.iter().filter(|l| l.kind == "games") {
            for (c, n) in super::consoles::library_counts(host, &lib.id).await {
                *totals.entry(c).or_insert(0) += n;
            }
        }
    }
    let records = app.bios_records();
    for v in &mut views {
        v.total_games = totals.get(&v.console.id).copied().unwrap_or(0);
        for b in &v.console.bios {
            if system.join(&b.file).exists() || (b.required && crate::bios::bios_rule_met(&v.console, &system)) {
                v.bios_found.push(b.file.clone());
            }
        }
        let using = crate::bios::default_bios(&v.console, &system);
        v.bios_files = crate::bios::bios_files_for(&v.console.id, &system, &records, &using)
            .into_iter()
            .filter_map(|f| serde_json::to_value(f).ok())
            .collect();
        if !v.installed.is_empty() && v.reason != "gpu" {
            // a BIOS wouldn't help otherwise
            let (core, blocked) = e.cores.playable(&v.console, &v.default_core, &system);
            if core.is_none()
                && let Some(b) = blocked
            {
                v.blocked = missing_bios(&b.id, &system);
            }
        }
    }
    views
}

/// `GET /gaming`: the settings page's view of what this server can do. `encoders` is the hardware
/// encoders that open here, each with whether games may use it (`hwEncoders`), or null when the
/// server couldn't say.
pub async fn do_gaming(app: &App, host: &HostClient, who: &Who) -> Done {
    who.admin_only()?;
    let e = app.engine()?;
    let runner_name = if app.rooms().is_some() { "wittyplay-game-runner" } else { "" };
    let views = gaming_consoles(app, host).await;
    // The card as the page shows it: a check that found none says why in words that can be acted on.
    let mut gpu = app.gpu_status(host).await;
    if gpu.name.is_empty() && !gpu.error.is_empty() {
        gpu.error = crate::platforms::explain_missing(&crate::platforms::plain_gpu_reason(&gpu.error));
    }
    let unpacked = app.play.archives(app).map_or(0, |c| c.used());
    let encoders = match crate::encoders::encoders(app, host).await {
        Ok(e) => json!(e.hardware),
        Err(e) => {
            tracing::warn!(cat = "games", err = %e, "the server's encoders couldn't be asked");
            Value::Null
        }
    };
    Ok((
        200,
        json!({
            "runner": runner_name, "encoders": encoders, "consoles": views, "cores": e.cores.list(), "canDownload": can_download(),
            "coresDir": e.cores.dir, "systemDir": e.system, "running": app.play.manager.count(), "unpackedBytes": unpacked, "gpu": gpu,
            "biosFolder": wittyplay_core::bios::BIOS_FOLDER_NAME,
        }),
    ))
}

async fn gaming(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_gaming(&app, cx.host(), &who).await))
}

// ---- installing and removing ----

/// `POST /gaming/cores/{id}/install`.
pub async fn do_install(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    if !core_id_ok(id) || !offered(id) {
        return Err(Fail::not_found("this server does not offer that core"));
    }
    let e = app.engine()?;
    // Not published for this platform: said plainly, with what to use instead, rather than found
    // out from the download server's 404.
    let (has, known) = core_build_for(id, &e.host_os, host_goarch());
    if known && !has {
        let why = app.gpu_missing(host).await;
        let alt = alternative_core(id, &e.host_os, |_| true, || why.clone());
        return Ok((409, Value::Object(no_build_refusal(&offered_core_name(id), alt.as_ref()))));
    }
    // The module asks the host to place the file (verify_native) as the person who asked.
    e.native.set(host);
    let cancel = Arc::new(AtomicBool::new(false));
    let (eng, flag, cid) = (e.clone(), cancel.clone(), id.to_string());
    let job = tokio::task::spawn_blocking(move || eng.cores.install(&cid, &flag));
    let res = match tokio::time::timeout(e.opts.install_limit.unwrap_or(Duration::from_secs(5 * 60)), job).await {
        Ok(r) => r.map_err(|e| wittyplay_cores::Error(e.to_string())).and_then(|r| r),
        Err(_) => {
            cancel.store(true, Ordering::SeqCst);
            Err(wittyplay_cores::Error("the install took too long".into()))
        }
    };
    let c = match res {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!(cat = "games", core = id, err = %err, "could not install a core");
            let text = err.to_string();
            if text == wittyplay_cores::CHANGED_AT_SOURCE {
                // The other cores come from the same source, so only one that is here already is sure to work.
                let why = app.gpu_missing(host).await;
                let ready = |other: &str| e.cores.find(other).is_some() && wittyplay_core::bios::missing_bios(other, &e.system).is_empty();
                let alt = alternative_core(id, &e.host_os, ready, || why.clone());
                let mut msg = format!("{} can't be installed now. {text}", offered_core_name(id));
                if let Some(a) = &alt {
                    msg.push_str(&format!(" {} is already here and plays {} games.", a.name, a.console));
                }
                return Ok((502, json!({"error": msg, "changedAtSource": true, "alternative": alt})));
            }
            if text.contains("404") {
                // The table said it was there; the download server says not now.
                let why = app.gpu_missing(host).await;
                let alt = alternative_core(id, &e.host_os, |_| true, || why.clone());
                let mut out = no_build_refusal(&offered_core_name(id), alt.as_ref());
                let mut msg = format!(
                    "{} isn't on the download server for {} right now.",
                    offered_core_name(id),
                    platform_words(host_goos(), host_goarch())
                );
                if let Some(a) = &alt {
                    msg.push_str(&format!(" {} plays {} games here instead.", a.name, a.console));
                }
                out.insert("error".into(), msg.into());
                return Ok((502, Value::Object(out)));
            }
            return Ok((502, json!({"error": format!("The core could not be installed: {text}")})));
        }
    };
    // The cores offered come unsigned from the build server, and Windows' Smart App Control
    // wouldn't let one load: taken out again, with the reason, rather than left to fail a game.
    if cfg!(windows) {
        let lib = e.cores.dir.join(format!("{id}_libretro.dll"));
        if let Err(err) = wittyplay_appcontrol::check_install(
            &lib,
            "this core",
            "Signed game cores are planned; until then, games can't start on a PC with Smart App Control on.",
        ) {
            let _ = e.cores.remove(id);
            tracing::warn!(cat = "games", core = id, "core refused: Smart App Control");
            return Ok((409, json!({"error": err.to_string()})));
        }
    }
    if let Some(c) = &c {
        tracing::info!(cat = "games", core = id, sha256 = %c.sha256, "core installed");
    }
    Ok((200, serde_json::to_value(&c).map_err(|e| Fail::failed("the answer could not be written", e))?))
}

/// `GET /gaming/cores/{id}/install`: how far an install of this core has got, while one is under
/// way: bytes received and the download's size (0 when the download server didn't say).
pub fn do_install_progress(app: &App, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    if !core_id_ok(id) {
        return Err(Fail::not_found("not found"));
    }
    let got = app.engine()?.cores.install_progress(id);
    let (received, total) = got.unwrap_or((0, 0));
    Ok((200, json!({"installing": got.is_some(), "received": received, "total": total})))
}

/// `DELETE /gaming/cores/{id}`.
pub async fn do_remove(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    if !core_id_ok(id) || !valid_id(id) {
        return Err(Fail::not_found("not found"));
    }
    let e = app.engine()?;
    // The file is in the folder only the host may write to: it removes it.
    let from_host = host.remove_native(&wittyplay_cores::file_name(id)).await.is_ok();
    if e.cores.remove(id).is_err() && !from_host {
        return Err(Fail::not_found("this core isn't one this server installed"));
    }
    Ok((200, json!({"ok": true})))
}

/// `DELETE /gaming/unpacked`: empties the unpacked games cache, apart from what's being played.
pub fn do_unpacked_clear(app: &App, who: &Who) -> Done {
    who.admin_only()?;
    let mut used = 0;
    if let Ok(c) = app.play.archives(app) {
        c.clear();
        used = c.used();
    }
    Ok((200, json!({"unpackedBytes": used})))
}

// ---- the core picker ----

/// One core in the picker.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CoreChoice {
    pub id: String,
    pub name: String,
    pub license: String,
    #[serde(rename = "nonCommercial", skip_serializing_if = "std::ops::Not::not")]
    pub non_commercial: bool,
    /// It's on this server, and `source` says from where.
    pub installed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// It isn't, and installing it here would work.
    #[serde(rename = "canInstall", skip_serializing_if = "std::ops::Not::not")]
    pub can_install: bool,
    /// It needs support files this version can't install yet.
    #[serde(rename = "filesUnavailable", skip_serializing_if = "std::ops::Not::not")]
    pub files_unavailable: bool,
    /// The core this server would pick for the console.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recommended: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub strength: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// What a person reads before it is downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terms: Option<wittyplay_core::terms::Terms>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub support: Option<CoreSupport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bios: Option<CoreBiosNeed>,
    #[serde(skip_serializing_if = "is_zero")]
    pub starts: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub failures: i64,
    #[serde(skip_serializing_if = "is_zero_f")]
    pub seconds: f64,
    #[serde(rename = "lastError", skip_serializing_if = "String::is_empty")]
    pub last_error: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub best: bool,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}
fn is_zero_f(n: &f64) -> bool {
    *n == 0.0
}

/// A BIOS a core won't start without: any one of `files`, and whether this server has one.
#[derive(Debug, Clone, Serialize)]
pub struct CoreBiosNeed {
    pub files: Vec<String>,
    pub found: bool,
}

/// The picker's answer.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CoreChoicesView {
    pub console: String,
    /// What was chosen at this level: the game's own core, or the console's default; "" for none.
    pub choice: String,
    /// For a game, its console's.
    #[serde(rename = "consoleDefault", skip_serializing_if = "String::is_empty")]
    pub console_default: String,
    /// What plays now, after a missing BIOS or graphics card is taken into account; "" when nothing would.
    pub effective: String,
    #[serde(rename = "canDownload")]
    pub can_download: bool,
    pub choices: Vec<CoreChoice>,
}

/// The BIOS a core won't start without, from its traits or its note, and whether this server has
/// one; none for a core that starts without.
pub fn core_bios(id: &str, system: &std::path::Path) -> Option<CoreBiosNeed> {
    if let Some(rule) = traits(id).required_bios {
        return Some(CoreBiosNeed { files: vec![rule.example.to_string()], found: missing_bios(id, system).is_empty() });
    }
    let n: CoreNote = core_note_for(id)?;
    if n.bios.is_empty() {
        return None;
    }
    let found = n.bios.iter().any(|f| std::fs::metadata(system.join(f)).is_ok_and(|m| m.is_file()));
    Some(CoreBiosNeed { files: n.bios.iter().map(|s| s.to_string()).collect(), found })
}

/// A core from the table for this console that's here, or an approved custom core assigned to it.
pub fn core_fits_console(app: &App, console: &Console, id: &str) -> bool {
    let Ok(e) = app.engine() else { return false };
    for c in e.cores.list() {
        if c.id != id || c.unapproved {
            continue;
        }
        if c.source == SOURCE_CUSTOM {
            return c.consoles.contains(&console.id) || console_lists_core(console, id);
        }
        return console_lists_core(console, id);
    }
    false
}

/// Lists a console's cores for the picker; `item` is 0 for the console's default.
pub async fn core_choices(app: &App, host: &HostClient, console: &Console, item: i64) -> CoreChoicesView {
    let mut out = CoreChoicesView { console: console.id.clone(), can_download: can_download(), ..Default::default() };
    let Ok(e) = app.engine() else { return out };
    let prefs = preferred_cores(app);
    if item != 0 {
        out.choice = game_core_choice(app, item);
        out.console_default = prefs.get(&console.id).cloned().unwrap_or_default();
    } else {
        out.choice = prefs.get(&console.id).cloned().unwrap_or_default();
    }
    if let Some(c) = pick_core(app, host, console, item).await.core {
        out.effective = c.id;
    }
    let all = e.cores.list();
    let have: HashMap<&str, &Core> = all.iter().filter(|c| !c.unapproved).map(|c| (c.id.as_str(), c)).collect();
    let mut no_gpu: Option<String> = None;
    let mut recommended = false;
    // One that isn't made for this system and isn't here is left out: it can't be had.
    let mut offers = console.clone();
    only_cores_for(&mut offers, &e.host_os, |id| have.contains_key(id));
    for want in &offers.cores {
        let gpu_core = traits(&want.id).gpu;
        if gpu_core && no_gpu.is_none() {
            no_gpu = Some(app.gpu_missing(host).await);
        }
        let support = core_support_for(&want.id, gpu_core, no_gpu.as_deref().unwrap_or(""), &e.host_os);
        let mut c = CoreChoice { id: want.id.clone(), name: want.name.clone(), license: want.license.clone(), ..Default::default() };
        if let Some(got) = have.get(want.id.as_str()) {
            c.installed = true;
            c.source = got.source.clone();
        }
        let plays_here = support.here.build && support.here.draws != DRAWS_NONE;
        c.files_unavailable = !c.installed && e.cores.support_unavailable(&want.id);
        c.can_install = !c.installed && out.can_download && plays_here && offered(&want.id) && !c.files_unavailable;
        if plays_here && !recommended {
            c.recommended = true;
            recommended = true;
        }
        if let Some(n) = core_note_for(&want.id) {
            c.strength = n.strength.to_string();
            c.about = n.about.to_string();
            c.terms = n.terms;
        }
        c.support = Some(support);
        c.bios = core_bios(&want.id, &e.system);
        out.choices.push(c);
    }
    // An administrator's own cores for this console, which are installed by being added.
    for c in &all {
        if c.source != SOURCE_CUSTOM || c.unapproved || !c.consoles.contains(&console.id) || console_lists_core(console, &c.id) {
            continue;
        }
        out.choices.push(CoreChoice {
            id: c.id.clone(),
            name: c.name.clone(),
            license: c.license.clone(),
            non_commercial: c.non_commercial,
            installed: true,
            source: c.source.clone(),
            ..Default::default()
        });
    }
    if item != 0 {
        let ids: Vec<String> = out.choices.iter().map(|c| c.id.clone()).collect();
        let stats = best_core(app, item, &ids);
        for (c, o) in out.choices.iter_mut().zip(stats) {
            (c.starts, c.failures, c.seconds, c.last_error, c.best) =
                (o.starts, o.failures, o.seconds, o.last_error, o.best && c.installed);
        }
    }
    out
}

/// How a core has done on a game.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GameCoreOption {
    pub id: String,
    pub name: String,
    pub source: String,
    pub license: String,
    #[serde(rename = "nonCommercial", skip_serializing_if = "std::ops::Not::not")]
    pub non_commercial: bool,
    pub starts: i64,
    pub failures: i64,
    pub seconds: f64,
    #[serde(rename = "lastError", skip_serializing_if = "String::is_empty")]
    pub last_error: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub best: bool,
    /// How it draws on this server, for the cores this server offers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub here: Option<PlatformSupport>,
}

/// Fills in how each core has done on this game, and marks the one that has done best: nothing has
/// gone wrong with it, and it has been played the longest. A few seconds' play says nothing, so
/// nothing is marked until there's a minute of evidence.
pub fn best_core(app: &App, item: i64, ids: &[String]) -> Vec<GameCoreOption> {
    let mut stats: HashMap<String, GameCoreOption> = HashMap::new();
    if let Ok(db) = app.db() {
        let c = db.lock();
        if let Ok(mut st) = c.prepare("SELECT core_id, starts, failures, seconds, last_error FROM game_core_plays WHERE item_id = ?") {
            let rows = st.query_map([item], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    GameCoreOption {
                        starts: r.get(1)?,
                        failures: r.get(2)?,
                        seconds: r.get(3)?,
                        last_error: r.get(4)?,
                        ..Default::default()
                    },
                ))
            });
            if let Ok(rows) = rows {
                stats.extend(rows.flatten());
            }
        }
    }
    let mut out: Vec<GameCoreOption> =
        ids.iter().map(|id| GameCoreOption { id: id.clone(), ..stats.get(id).cloned().unwrap_or_default() }).collect();
    for (o, id) in out.iter_mut().zip(ids) {
        o.id = id.clone();
    }
    let (mut best, mut score) = (None, 0.0);
    for (i, o) in out.iter().enumerate() {
        if o.starts == 0 || o.seconds < 60.0 {
            continue;
        }
        let rate = (1.0 - o.failures as f64 / o.starts as f64).max(0.0);
        let v = rate * o.seconds;
        if v > score {
            (best, score) = (Some(i), v);
        }
    }
    if let Some(i) = best {
        out[i].best = true;
    }
    out
}

/// `GET /gaming/consoles/{console}/core`: the console's cores for the picker, and its default.
pub async fn do_console_core_get(app: &App, host: &HostClient, who: &Who, console: &str) -> Done {
    who.admin_only()?;
    let Some(c) = by_id(console) else { return Err(Fail::not_found("not found")) };
    Ok((200, serde_json::to_value(core_choices(app, host, &c, 0).await).map_err(|e| Fail::failed("the answer could not be written", e))?))
}

/// `PUT /gaming/consoles/{console}/core {core}`: the core a console plays with unless a game says
/// otherwise. An empty core goes back to the first one here.
pub async fn do_console_core_put(app: &App, host: &HostClient, who: &Who, console: &str, raw: &[u8]) -> Done {
    who.admin_only()?;
    let Some(c) = by_id(console) else { return Err(Fail::not_found("not found")) };
    let b: CoreBody = body(raw, 1 << 20)?;
    if !b.core.is_empty() && !core_fits_console(app, &c, &b.core) {
        return Err(Fail::bad("that core isn't available for this console"));
    }
    let mut prefs = preferred_cores(app);
    if b.core.is_empty() {
        prefs.remove(&c.id);
    } else {
        prefs.insert(c.id.clone(), b.core.clone());
    }
    app.set_config(SETTING_CORES, Some(&prefs))?;
    audit_core(host, who, "console-default", &b.core, &c.id).await;
    Ok((200, json!({"core": b.core})))
}

#[derive(serde::Deserialize, Default)]
struct CoreBody {
    #[serde(default)]
    core: String,
}

/// `GET /gaming/games/{id}/core`: what would play this game, and what else could: choices for the
/// picker, and options, the installed ones.
pub async fn do_game_core_get(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    let it = personal_game(host, route_game(id)?).await?;
    let item = it.id;
    let e = app.engine()?;
    let c = by_id(&it.console);
    let mut options: Vec<GameCoreOption> = Vec::new();
    if let Some(c) = &c {
        let mut no_gpu: Option<String> = None;
        let mut shown: Vec<(Core, Option<PlatformSupport>)> = Vec::new();
        for k in e.cores.list() {
            if !k.unapproved && core_fits_console(app, c, &k.id) {
                let mut here = None;
                if k.source != SOURCE_CUSTOM {
                    let gpu_core = traits(&k.id).gpu;
                    if gpu_core && no_gpu.is_none() {
                        no_gpu = Some(app.gpu_missing(host).await);
                    }
                    here = Some(core_support_for(&k.id, gpu_core, no_gpu.as_deref().unwrap_or(""), &e.host_os).here);
                }
                shown.push((k, here));
            }
        }
        let ids: Vec<String> = shown.iter().map(|(k, _)| k.id.clone()).collect();
        options = best_core(app, item, &ids);
        for (o, (k, here)) in options.iter_mut().zip(shown) {
            (o.name, o.source, o.license, o.non_commercial, o.here) = (k.name, k.source, k.license, k.non_commercial, here);
        }
    }
    let mut out = json!({"choice": game_core_choice(app, item), "effective": "", "options": options, "choices": []});
    if let Some(c) = &c {
        let v = core_choices(app, host, c, item).await;
        out["effective"] = v.effective.into();
        out["consoleDefault"] = if v.console_default.is_empty() { Value::Null } else { v.console_default.into() };
        if out["consoleDefault"].is_null() {
            out.as_object_mut().map(|m| m.remove("consoleDefault"));
        }
        out["choices"] = serde_json::to_value(v.choices).unwrap_or_default();
        out["canDownload"] = v.can_download.into();
        out["console"] = v.console.into();
    }
    Ok((200, out))
}

/// `PUT /gaming/games/{id}/core {core}`: this game's own core; empty for the console's.
pub async fn do_game_core_put(app: &App, host: &HostClient, who: &Who, id: &str, raw: &[u8]) -> Done {
    who.admin_only()?;
    let it = personal_game(host, route_game(id)?).await?;
    let item = it.id;
    let b: CoreBody = body(raw, 1 << 20)?;
    let db = app.db()?;
    if b.core.is_empty() {
        db.lock()
            .execute("DELETE FROM game_core_choice WHERE item_id = ?", [item])
            .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    } else {
        let Some(c) = by_id(&it.console).filter(|c| core_fits_console(app, c, &b.core)) else {
            return Err(Fail::bad("that core isn't available for this game's console"));
        };
        let _ = c;
        db.lock()
            .execute(
                "INSERT INTO game_core_choice(item_id, core_id) VALUES(?,?) ON CONFLICT(item_id) DO UPDATE SET core_id = excluded.core_id",
                params![item, b.core],
            )
            .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    }
    audit_core(host, who, "game-core", &b.core, &format!("item {item}")).await;
    Ok((200, json!({"core": b.core})))
}

async fn install(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_install(&app, cx.host(), &who, &id).await))
}

async fn install_progress(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_install_progress(&app, &who, &id)))
}

async fn remove(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_remove(&app, cx.host(), &who, &id).await))
}

async fn unpacked_clear(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_unpacked_clear(&app, &who)))
}

async fn console_core_get(witty::web::State(app): AppState, cx: Cx, Path(console): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_console_core_get(&app, cx.host(), &who, &console).await))
}

async fn console_core_put(witty::web::State(app): AppState, cx: Cx, Path(console): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_console_core_put(&app, cx.host(), &who, &console, &raw).await))
}

async fn game_core_get(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_game_core_get(&app, cx.host(), &who, &id).await))
}

async fn game_core_put(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_game_core_put(&app, cx.host(), &who, &id, &raw).await))
}

/// Keeps the two unused imports honest in non-test builds.
#[allow(dead_code)]
fn _types(_: (CoreAlternative, BTreeMap<String, String>)) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::coretest::{Games, game, put_cores, set_card, test_app};
    use crate::testhost::serve;
    use wittyplay_stream::gpu::GpuProbe;

    fn admin() -> Who {
        Who { id: 1, admin: true, ..Default::default() }
    }

    fn other() -> Who {
        Who { id: 2, ..Default::default() }
    }

    fn card() -> GpuProbe {
        GpuProbe { name: "A test card".into(), ..GpuProbe::default() }
    }

    /// A core that won't start without a BIOS says so, and says when one is there.
    #[test]
    fn core_bios_need() {
        let system = tempfile::tempdir().unwrap();
        assert!(core_bios("fceumm", system.path()).is_none(), "FCEUmm needs no BIOS");
        let b = core_bios("mednafen_psx", system.path()).unwrap();
        assert!(!b.found && !b.files.is_empty(), "Beetle PSX with no BIOS");
        std::fs::write(system.path().join("scph5502.bin"), vec![0u8; 512 << 10]).unwrap();
        assert!(core_bios("mednafen_psx", system.path()).unwrap().found, "Beetle PSX with a European BIOS");
    }

    /// The picker's view of a console: every core it can play on, installed or not, with what each
    /// is good at, where it runs, and whether it can be installed here; and only for administrators.
    #[tokio::test]
    async fn core_choices_for_a_console() {
        let dir = tempfile::tempdir().unwrap();
        let app = test_app(dir.path());
        set_card(&app, card());
        let games = Games::of(vec![game(7, 1, "nes")]);
        let (_d, host) = serve(games.clone()).await;
        let body = br#"{"core":"nestopia"}"#;
        for (name, r) in [
            ("GET console core", do_console_core_get(&app, &host, &other(), "nes").await),
            ("PUT console core", do_console_core_put(&app, &host, &other(), "nes", body).await),
            ("POST install", do_install(&app, &host, &other(), "fceumm").await),
            ("DELETE core", do_remove(&app, &host, &other(), "fceumm").await),
            ("GET game core", do_game_core_get(&app, &host, &other(), "7").await),
            ("PUT game core", do_game_core_put(&app, &host, &other(), "7", body).await),
            ("DELETE unpacked", do_unpacked_clear(&app, &other())),
            ("GET install", do_install_progress(&app, &other(), "fceumm")),
        ] {
            assert_eq!(r.unwrap_err().status, 403, "{name} for someone who isn't an admin");
        }
        assert_eq!(do_console_core_get(&app, &host, &admin(), "nope").await.unwrap_err().status, 404, "an unknown console");
        assert_eq!(do_install_progress(&app, &admin(), "../evil").unwrap_err().status, 404, "a path is not a core name");

        put_cores(&app, &["nestopia"]);
        let (status, v) = do_console_core_get(&app, &host, &admin(), "nes").await.unwrap();
        assert_eq!(status, 200);
        assert_eq!(v["console"], "nes");
        let choices = v["choices"].as_array().unwrap();
        assert!(choices.len() >= 3 && choices[0]["id"] == "fceumm", "{v}");
        for c in choices {
            assert!(
                !c["about"].as_str().unwrap_or_default().is_empty()
                    && c.get("support").is_some()
                    && !c["license"].as_str().unwrap_or_default().is_empty(),
                "{c}"
            );
        }
        let by = |id: &str| choices.iter().find(|c| c["id"] == id).unwrap();
        assert!(by("nestopia")["installed"] == true && by("nestopia").get("canInstall").is_none(), "an installed core");
        let f = by("fceumm");
        assert!(
            f["installed"] == false
                && f["canInstall"].as_bool().unwrap_or(false) == can_download()
                && f["recommended"] == true
                && !f["strength"].as_str().unwrap().is_empty(),
            "a core to install: {f}"
        );
        assert!(v["effective"] == "nestopia" && v["choice"] == "", "with only Nestopia installed it plays, and nothing was chosen");

        // A core that isn't here can't be chosen; one that is, can, and it's written down.
        assert_eq!(do_console_core_put(&app, &host, &admin(), "nes", br#"{"core":"mesen"}"#).await.unwrap_err().status, 400);
        assert_eq!(do_console_core_put(&app, &host, &admin(), "nes", body).await.unwrap().0, 200);
        let (_, v) = do_console_core_get(&app, &host, &admin(), "nes").await.unwrap();
        assert!(v["choice"] == "nestopia" && preferred_cores(&app)["nes"] == "nestopia" && games.audited("console-default"));
        // Nothing is being installed.
        let (_, p) = do_install_progress(&app, &admin(), "fceumm").unwrap();
        assert_eq!(p["installing"], false);
        // The consoles every signed-in person sees carry the same lines.
        let (_, list) = crate::api::consoles::do_consoles(&app, &host, &other(), None).await.unwrap();
        let nes = list.as_array().unwrap().iter().find(|c| c["id"] == "nes").unwrap();
        assert_eq!(nes["coreAbout"]["fceumm"]["about"], core_note_for("fceumm").unwrap().about);
    }

    /// A game's own core: what could play it, choosing one that fits, and going back to the console's.
    /// The settings page's view: for administrators, with the consoles, cores and the card.
    #[tokio::test]
    async fn the_gaming_view() {
        let dir = tempfile::tempdir().unwrap();
        let app = test_app(dir.path());
        set_card(&app, card());
        put_cores(&app, &["fceumm"]);
        let (_d, host) = serve(Games::of(vec![game(7, 1, "nes")])).await;
        assert_eq!(do_gaming(&app, &host, &other()).await.unwrap_err().status, 403);
        let (status, v) = do_gaming(&app, &host, &admin()).await.unwrap();
        assert_eq!(status, 200);
        for k in [
            "runner",
            "encoders",
            "consoles",
            "cores",
            "canDownload",
            "coresDir",
            "systemDir",
            "running",
            "unpackedBytes",
            "gpu",
            "biosFolder",
        ] {
            assert!(v.get(k).is_some(), "no {k}");
        }
        let nes = v["consoles"].as_array().unwrap().iter().find(|c| c["id"] == "nes").unwrap();
        assert!(nes["totalGames"] == 1 && nes["ready"] == true, "{nes}");
        assert_eq!(v["gpu"]["name"], "A test card");
        assert_eq!(v["cores"].as_array().unwrap().len(), 1);
        assert_eq!(v["encoders"][0], json!({"name": "h264_nvenc", "label": "NVENC", "on": true}), "{}", v["encoders"]);
        assert_eq!(v["encoders"][1]["name"], "h264_qsv");
    }

    #[tokio::test]
    async fn a_games_own_core() {
        let dir = tempfile::tempdir().unwrap();
        let app = test_app(dir.path());
        set_card(&app, card());
        put_cores(&app, &["fceumm", "nestopia"]);
        let (_d, host) = serve(Games::of(vec![game(7, 1, "nes")])).await;
        assert_eq!(do_game_core_get(&app, &host, &admin(), "8").await.unwrap_err().status, 404, "a game the server doesn't have");
        assert_eq!(
            do_game_core_put(&app, &host, &admin(), "7", br#"{"core":"snes9x"}"#).await.unwrap_err().status,
            400,
            "another console's core"
        );
        assert_eq!(do_game_core_put(&app, &host, &admin(), "7", br#"{"core":"nestopia"}"#).await.unwrap().0, 200);
        crate::decide::note_core_play(&app, "nestopia", 7, 2, 0, 600.0, "");
        crate::decide::note_core_play(&app, "fceumm", 7, 2, 2, 900.0, "it crashed");
        let (status, v) = do_game_core_get(&app, &host, &admin(), "7").await.unwrap();
        assert_eq!(status, 200);
        assert!(v["choice"] == "nestopia" && v["effective"] == "nestopia" && v["options"].as_array().unwrap().len() == 2, "{v}");
        for o in v["options"].as_array().unwrap() {
            assert!((o["id"] == "nestopia") == o.get("best").is_some_and(|b| b == true) && o.get("here").is_some(), "{o}");
            if o["id"] == "fceumm" {
                assert!(o["failures"] == 2 && o["lastError"] == "it crashed", "how FCEUmm went: {o}");
            }
        }
        assert_eq!(do_game_core_put(&app, &host, &admin(), "7", br#"{"core":""}"#).await.unwrap().0, 200);
        assert_eq!(game_core_choice(&app, 7), "");
    }
}
