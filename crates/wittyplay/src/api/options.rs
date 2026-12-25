// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's game settings, at each level, and what a game's core offers.
//! A person's levels are in `wittyplay_settings`; what everyone starts with (`gamingDefaults` and
//! `gamingDefaults.<console>`) the module keeps for itself (`App::config`); the server's limits
//! (`gamingMaxSpeed`, `gamingRewindMB`, `gamingRunAhead`) are the administrator's settings. What a
//! core last said it offers is in `wittyplay_core_options`.

use super::AppState;
use crate::app::App;
use crate::common::read_json;
use crate::consoles::console_known;
use crate::gameitem::{personal_game, visible_game};
use crate::web::{Done, Fail, Who, done, first};
use bytes::Bytes;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use witty::host::HostClient;
use witty::web::{Path, Query, Response, Router, State, get, post};
use witty::{Cx, Problem};
use wittyplay_core::consoles::TEST_CONSOLE;
use wittyplay_core::custom::{CustomInput, MAX_CUSTOM_SIZE, parse_custom};
use wittyplay_core::settings::{
    BUILTIN_PRESETS, Issue, LEVEL_CONSOLE, LEVEL_GAME, LEVEL_PERSON, LEVEL_SERVER, LEVEL_SERVER_CONSOLE, Layer, Limits, NamedLayer,
    OptionInfo, SETTINGS, check_options, control_for, resolve,
};
use wittyplay_stream::Session;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/settings/schema", get(schema))
        .route("/games/settings", get(get_settings).put(put_settings))
        .route("/games/settings/validate", post(validate))
        .route("/games/{id}/core-options", get(core_options))
}

const DEFAULTS_KEY: &str = "gamingDefaults";

fn defaults_setting(console: &str) -> String {
    if console.is_empty() { DEFAULTS_KEY.into() } else { format!("{DEFAULTS_KEY}.{console}") }
}

fn fail(e: impl std::fmt::Display) -> Fail {
    Fail::new(500, "PLAY500", e.to_string())
}

/// One of the administrator's settings as a number, written as one or as words.
async fn config_number(app: &App, host: &HostClient, key: &str) -> Option<f64> {
    let v = app.settings.values(host).await.ok()?;
    match v.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// One of the administrator's settings as yes or no (true, 1 or "1"), or `def`.
async fn config_bool(app: &App, host: &HostClient, key: &str, def: bool) -> bool {
    if let Ok(v) = app.settings.values(host).await
        && let Some(Value::Bool(b)) = v.get(key)
    {
        return *b;
    }
    config_number(app, host, key).await.map_or(def, |f| f != 0.0)
}

/// The fastest a game may be made to run and the rewind memory it may hold (in MB) when nobody has said:
/// a small machine has less to spare.
fn default_limits(cpus: usize) -> (f64, i64) {
    if cpus < 4 { (2.0, 16) } else { (4.0, 32) }
}

/// What this server allows, whatever anyone's settings say.
pub async fn game_limits(app: &App, host: &HostClient) -> Limits {
    let (mut speed, mut rewind) = default_limits(std::thread::available_parallelism().map_or(1, |n| n.get()));
    // Then the performance profile, then what an administrator set by hand.
    let p: BTreeMap<String, String> =
        super::performance::profile(app).settings.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    if let Some(v) = p.get("gamingMaxSpeed").and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 1.0) {
        speed = v.min(wittyplay_ipc::SPEED_MAX);
    }
    if let Some(v) = p.get("gamingRewindMB").and_then(|v| v.parse::<i64>().ok()).filter(|v| *v >= 0) {
        rewind = v;
    }
    let run_ahead = p.get("gamingRunAhead").map(String::as_str) != Some("0");
    if let Some(v) = config_number(app, host, "gamingMaxSpeed").await.filter(|v| *v >= 1.0) {
        speed = v.min(wittyplay_ipc::SPEED_MAX);
    }
    if let Some(v) = config_number(app, host, "gamingRewindMB").await.filter(|v| *v >= 0.0) {
        rewind = (v as i64).min(wittyplay_ipc::REWIND_BYTES_MAX >> 20);
    }
    Limits { max_speed: speed, rewind_bytes: rewind << 20, run_ahead: config_bool(app, host, "gamingRunAhead", run_ahead).await }
}

/// What an administrator set for everyone.
fn server_game_layer(app: &App, console: &str) -> Layer {
    app.config::<Layer>(&defaults_setting(console)).ok().flatten().unwrap_or_default()
}

/// Turns rewind on in the everyone-on-this-console layer of a console that rewinds by default,
/// unless an administrator has said either way. It changes what's read, never what's stored.
fn with_rewind_default(console: &str, server: &Layer, server_console: &mut Layer) {
    const KEY: &str = "emulation.rewind";
    if !crate::consoles::console_rewinds(console) || server.values.contains_key(KEY) || server_console.values.contains_key(KEY) {
        return;
    }
    server_console.values.insert(KEY.into(), Value::Bool(true));
}

/// Reads one level of a person's settings. An empty console and item is everything they play; a
/// console is that console's games; an item is one game.
pub fn game_layer(app: &App, user: i64, console: &str, item: i64) -> Result<Layer, Fail> {
    let data: Option<String> = app
        .db()?
        .lock()
        .query_row(
            "SELECT data FROM wittyplay_settings WHERE user_id = ? AND console = ? AND item_id = ?",
            params![user, console, item],
            |r| r.get(0),
        )
        .optional()
        .map_err(fail)?;
    // something unreadable never stops a game starting
    Ok(data.and_then(|d| serde_json::from_str(&d).ok()).unwrap_or_default())
}

/// Replaces one level. An empty one takes no row.
pub(super) fn set_game_layer(app: &App, user: i64, console: &str, item: i64, l: &Layer) -> Result<(), Fail> {
    let db = app.db()?;
    let c = db.lock();
    if l.is_empty() {
        c.execute("DELETE FROM wittyplay_settings WHERE user_id = ? AND console = ? AND item_id = ?", params![user, console, item])
            .map_err(fail)?;
        return Ok(());
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    c.execute(
        "INSERT INTO wittyplay_settings(user_id, console, item_id, data, updated_at) VALUES(?,?,?,?,?)
         ON CONFLICT(user_id, console, item_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        params![user, console, item, serde_json::to_string(l).map_err(fail)?, now],
    )
    .map_err(fail)?;
    Ok(())
}

/// An image that has been deleted is no longer around anyone's picture: every level of the person's
/// settings that named it goes back to what the levels above say, which is none unless set.
pub fn forget_bezel(app: &App, user: i64, bezel: i64) -> Result<(), Fail> {
    let levels: Vec<(String, i64)> = {
        let db = app.db()?;
        let c = db.lock();
        let mut st = c.prepare("SELECT console, item_id FROM wittyplay_settings WHERE user_id = ?").map_err(fail)?;
        let rows = st.query_map([user], |r| Ok((r.get(0)?, r.get(1)?))).map_err(fail)?;
        rows.collect::<Result<_, _>>().map_err(fail)?
    };
    for (console, item) in levels {
        let mut l = game_layer(app, user, &console, item)?;
        if l.values.get("display.bezelImage").and_then(Value::as_f64) != Some(bezel as f64) {
            continue;
        }
        l.values.remove("display.bezelImage");
        if l.values.get("display.bezel").and_then(Value::as_str) == Some("image") {
            l.values.remove("display.bezel");
        }
        set_game_layer(app, user, &console, item, &l)?;
    }
    Ok(())
}

/// Every level that applies, least specific first, each with its name.
pub fn game_layers(app: &App, user: i64, console: &str, item: i64) -> Vec<(&'static str, Layer)> {
    let server = server_game_layer(app, "");
    let mut out = vec![];
    if !console.is_empty() {
        let mut everyone = server_game_layer(app, console);
        with_rewind_default(console, &server, &mut everyone);
        out.push((LEVEL_SERVER_CONSOLE, everyone));
    }
    out.insert(0, (LEVEL_SERVER, server));
    let mut add = |level, c: &str, id| {
        let l = game_layer(app, user, c, id).unwrap_or_else(|e| {
            tracing::warn!(cat = "games", err = %e.message, "reading game settings");
            Layer::default()
        });
        out.push((level, l));
    };
    add(LEVEL_PERSON, "", 0);
    if !console.is_empty() {
        add(LEVEL_CONSOLE, console, 0);
    }
    if item != 0 {
        add(LEVEL_GAME, "", item);
    }
    out
}

/// The levels as they are laid over each other.
pub fn named<'a>(layers: &'a [(&'static str, Layer)]) -> Vec<NamedLayer<'a>> {
    layers.iter().map(|(level, l)| NamedLayer { level, layer: Some(l) }).collect()
}

/// Lays a person's core options over the ones a game starts with.
pub fn over_options(base: &BTreeMap<String, String>, mine: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = base.clone();
    out.extend(mine.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

/// Keeps what a core said it offers, so settings screens can show it with no game running.
pub fn keep_core_options(app: &App, core: &str, list: &[OptionInfo]) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let r = app.db().and_then(|db| {
        let b = serde_json::to_string(list).map_err(fail)?;
        db.lock()
            .execute(
                "INSERT INTO wittyplay_core_options(core, data, updated_at) VALUES(?,?,?)
                 ON CONFLICT(core) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
                params![core, b, now],
            )
            .map(|_| ())
            .map_err(fail)
    });
    if let Err(e) = r {
        tracing::warn!(cat = "games", err = %e.message, "keeping a core's options");
    }
}

fn core_option_list(app: &App, core: &str) -> Option<Vec<OptionInfo>> {
    let data: String =
        app.db().ok()?.lock().query_row("SELECT data FROM wittyplay_core_options WHERE core = ?", [core], |r| r.get(0)).ok()?;
    serde_json::from_str(&data).ok()
}

/// The game this person is playing, if it's that one (`item` 0: any).
fn running_game(app: &App, user: i64, item: i64) -> Option<Arc<Session>> {
    if item == 0 { app.play.manager.for_user(user) } else { super::play::session_for(app, user, item) }
}

/// What a core offers, as the settings pages describe an option.
fn option_info(o: &wittyplay_ipc::CoreOption) -> OptionInfo {
    OptionInfo {
        key: o.key.clone(),
        label: o.label.clone(),
        info: o.info.clone(),
        category: o.category.clone(),
        choices: o.choices.clone(),
        labels: o.labels.clone(),
        default: o.default.clone(),
        hidden: o.hidden,
    }
}

/// Tells this person's running game what's changed, so that a setting changed from a menu takes
/// effect at once. A change for some other game, or for a console it isn't, isn't its concern.
pub async fn apply_to_running_game(app: &App, host: &HostClient, user: i64, console: &str, item: i64) {
    let Some(sess) = running_game(app, user, item) else { return };
    if sess.safe() {
        return;
    }
    let game_console = sess.info().console;
    if !console.is_empty() && game_console != console {
        return;
    }
    let layers = game_layers(app, user, &game_console, sess.item_id());
    let res = resolve(&named(&layers));
    sess.set_auto_save(res.values.get("states.autoSave") != Some(&Value::Bool(false)));
    // What the game started with stays underneath, so a change doesn't put it back to the core's raw defaults.
    let resolution =
        super::performance::resolution_for(&super::performance::gaming_setting(app, host, "gamingResolution", "").await, &game_console);
    let system = app.dir.as_deref().map(|d| d.join("system")).unwrap_or_default();
    let base = wittyplay_core::traits::start_options(&game_console, sess.core_id(), &resolution, &system);
    let control = control_for(&res.values, game_limits(app, host).await);
    if let Err(e) = sess.apply(control, &over_options(&base, &res.core_options)) {
        tracing::debug!(cat = "games", err = %e, "applying game settings");
    }
}

/// Asking a core for its options loads it: one at a time, and a core that has nothing to say
/// without a game isn't asked again for a while.
static PROBE_SLOT: Semaphore = Semaphore::const_new(1);
static SILENT_CORES: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
const SILENT_CORE_FOR: Duration = Duration::from_secs(3600);

/// The core a console's games, or this game, use here, chosen the way a game is: its id and path, or `None` when
/// there is none or it may not be loaded (a custom core that is unapproved or has changed).
async fn game_core(app: &App, host: &HostClient, console: &str, item: i64) -> Option<(String, String, String)> {
    if console == TEST_CONSOLE {
        return Some(("test".into(), wittyplay_ipc::TEST_CORE.into(), String::new()));
    }
    let c = wittyplay_core::consoles::by_id(console)?;
    let core = app.engine().ok()?.cores.for_console(&c, &crate::decide::preferred_core(app, &c, item))?;
    // Asking a core what it offers loads it, which the same promise as playing it covers.
    if core.source == wittyplay_cores::SOURCE_CUSTOM && crate::custom::check_custom_core(app, host, &core).await.is_err() {
        return None;
    }
    let sha256 = if core.source == wittyplay_cores::SOURCE_CUSTOM { core.sha256 } else { String::new() };
    Some((core.id, core.path.to_string_lossy().into_owned(), sha256))
}

/// What the core for a console offers: from the running game, then what was kept, then by asking
/// the core. Says which core that was, too ("" for none).
pub async fn core_options_for(app: &App, host: &HostClient, user: i64, console: &str, item: i64) -> (Vec<OptionInfo>, String) {
    let (core_id, core_path, core_sha256) = if console == TEST_CONSOLE {
        ("test".to_string(), wittyplay_ipc::TEST_CORE.to_string(), String::new())
    } else {
        game_core(app, host, console, item).await.unwrap_or_default()
    };
    if core_id.is_empty() {
        return (vec![], String::new());
    }
    if let Some(sess) = running_game(app, user, item) {
        sess.wait_options().await;
        let opts = sess.core_options();
        if !opts.is_empty() {
            return (opts.iter().map(option_info).collect(), core_id);
        }
    }
    if let Some(list) = core_option_list(app, &core_id) {
        return (list, core_id);
    }
    if core_path.is_empty() {
        return (vec![], core_id);
    }
    if SILENT_CORES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&core_id).is_some_and(|at| at.elapsed() < SILENT_CORE_FOR)
    {
        return (vec![], core_id);
    }
    let Ok(_slot) = PROBE_SLOT.acquire().await else { return (vec![], core_id) };
    if let Err(e) = app.play.planner().configure(app, host).await {
        tracing::debug!(cat = "games", core = %core_id, err = %e, "asking a core for its options");
        return (vec![], core_id);
    }
    let (system, tmp) =
        (app.system_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(), app.data_dir().map(|d| d.join("tmp")));
    let asked = match tmp {
        Ok(tmp) => app
            .play
            .manager
            .probe_options(&core_path, &core_sha256, &system, &tmp)
            .await
            .map(|l| l.iter().map(option_info).collect::<Vec<_>>())
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.message),
    };
    match asked {
        Err(e) => {
            tracing::debug!(cat = "games", core = %core_id, err = %e, "asking a core for its options");
            (vec![], core_id)
        }
        Ok(opts) if opts.is_empty() => {
            // this core only says with a game loaded
            SILENT_CORES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(core_id.clone(), Instant::now());
            (vec![], core_id)
        }
        Ok(opts) => {
            keep_core_options(app, &core_id, &opts);
            (opts, core_id)
        }
    }
}

/// GET /games/settings/schema
pub fn do_schema() -> Done {
    use wittyplay_stream_consts as s;
    Ok((
        200,
        json!({"settings": &*SETTINGS, "presets": &*BUILTIN_PRESETS, "effects": &*wittyplay_core::settings::EFFECTS,
            "levels": [LEVEL_SERVER, LEVEL_SERVER_CONSOLE, LEVEL_PERSON, LEVEL_CONSOLE, LEVEL_GAME],
            "maxSlot": s::MAX_SLOT, "undoSlot": s::SLOT_UNDO, "prevAutoSlot": s::SLOT_PREV_AUTO}),
    ))
}

/// The slot numbers, which are the runner's (`wittyplay-ipc`).
mod wittyplay_stream_consts {
    pub const MAX_SLOT: i32 = wittyplay_ipc::MAX_STATE_SLOT;
    pub const SLOT_UNDO: i32 = wittyplay_ipc::SLOT_UNDO;
    pub const SLOT_PREV_AUTO: i32 = wittyplay_ipc::SLOT_PREV_AUTO;
}

/// Works out which console and game a request is about, from item or console: `None` when the game
/// isn't there or isn't the person's to see, or the console is unknown.
pub async fn game_scope(host: &HostClient, console_q: &str, item_q: i64) -> Option<(String, i64)> {
    if item_q != 0 {
        let it = visible_game(host, item_q).await.ok()?;
        return Some((it.console, it.id));
    }
    if !console_q.is_empty() && !console_known(console_q) {
        return None;
    }
    Some((console_q.to_string(), 0))
}

async fn settings_view(app: &App, host: &HostClient, user: i64, console: &str, item: i64) -> serde_json::Map<String, Value> {
    let layers = game_layers(app, user, console, item);
    let by_level: BTreeMap<&str, &Layer> = layers.iter().map(|(l, v)| (*l, v)).collect();
    let mut m = serde_json::Map::new();
    m.insert("resolved".into(), json!(resolve(&named(&layers))));
    m.insert("layers".into(), json!(by_level));
    m.insert("limits".into(), json!(game_limits(app, host).await));
    m.insert("console".into(), json!(console));
    m.insert("item".into(), json!(item));
    m
}

/// GET /games/settings?console=&item=
pub async fn do_get(app: &App, host: &HostClient, who: &Who, q: &[(String, String)]) -> Done {
    let item: i64 = first(q, "item").and_then(|v| v.parse().ok()).unwrap_or(0);
    let (console, item) = game_scope(host, first(q, "console").unwrap_or(""), item).await.ok_or_else(|| Fail::not_found("not found"))?;
    Ok((200, Value::Object(settings_view(app, host, who.id, &console, item).await)))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PutBody {
    level: String,
    console: String,
    item: i64,
    settings: BTreeMap<String, Value>,
    #[serde(rename = "coreOptions")]
    core_options: BTreeMap<String, Option<String>>,
    document: Option<String>,
    reset: bool,
}

/// Where a level lives.
enum Level {
    /// What everyone starts with: a key of the module's own settings.
    Server(String),
    /// A person's: console and game.
    Person(String, i64),
}

/// PUT /games/settings: changes one level: a patch (null removes a value), a whole settings file,
/// or a reset. Anyone may change their own; only an administrator can change what everyone starts with.
pub async fn do_put(app: &App, host: &HostClient, who: &Who, body: &[u8]) -> Done {
    let b: PutBody = read_json(body, MAX_CUSTOM_SIZE * 2, "these settings can't be read")?;
    let (console, item) = game_scope(host, &b.console, b.item).await.ok_or_else(|| Fail::not_found("not found"))?;
    let level = match b.level.as_str() {
        LEVEL_SERVER | LEVEL_SERVER_CONSOLE => {
            if !who.admin {
                return Err(Fail::new(403, "PLAY403", "only an administrator can change what everyone starts with"));
            }
            let mut key = defaults_setting("");
            if b.level == LEVEL_SERVER_CONSOLE {
                if console.is_empty() {
                    return Err(Fail::bad("which console?"));
                }
                key = defaults_setting(&console);
            }
            Level::Server(key)
        }
        LEVEL_PERSON | LEVEL_CONSOLE | LEVEL_GAME => {
            let (mut c, mut id) = (String::new(), 0);
            match b.level.as_str() {
                LEVEL_CONSOLE => {
                    if console.is_empty() {
                        return Err(Fail::bad("which console?"));
                    }
                    c = console.clone();
                }
                LEVEL_GAME => {
                    if item == 0 {
                        return Err(Fail::bad("which game?"));
                    }
                    id = item;
                }
                _ => {}
            }
            Level::Person(c, id)
        }
        _ => return Err(Fail::bad("unknown level")),
    };
    let read = || -> Layer {
        match &level {
            Level::Server(key) => app.config::<Layer>(key).ok().flatten().unwrap_or_default(),
            Level::Person(c, id) => game_layer(app, who.id, c, *id).unwrap_or_default(),
        }
    };
    let (mut layer, mut ignored, how) = (Layer::default(), Vec::<Issue>::new(), "patch");
    let how = if b.reset {
        "reset"
    } else if let Some(doc) = &b.document {
        let offered = custom_input(app, host, who.id, &console, item).await;
        let (parsed, rep) = parse_custom(doc.as_bytes(), &offered);
        if !rep.ok() {
            return Ok((422, json!({"error": "This settings file has mistakes, so nothing was changed.", "report": rep})));
        }
        layer = parsed.unwrap_or_default();
        ignored = rep.ignored;
        "document"
    } else {
        layer = read();
        ignored = layer.patch(&b.settings, &b.core_options);
        how
    };
    let written = match &level {
        Level::Server(key) => {
            if layer.is_empty() {
                app.set_config::<Layer>(key, None)
            } else {
                app.set_config(key, Some(&layer))
            }
        }
        Level::Person(c, id) => set_game_layer(app, who.id, c, *id, &layer),
    };
    if let Err(e) = written {
        tracing::warn!(cat = "games", level = %b.level, console = %console, item, user = who.id, err = %e.message, "could not save game settings");
        return Err(Fail::new(500, "PLAY500", e.message));
    }
    tracing::debug!(cat = "games", kind = "settings", level = %b.level, console = %console, item, how, ignored = ignored.len(), user = who.id, "game settings saved");
    apply_to_running_game(app, host, who.id, &console, item).await;
    let mut view = settings_view(app, host, who.id, &console, item).await;
    view.insert("ignored".into(), json!(ignored));
    Ok((200, Value::Object(view)))
}

/// What's known about the core a settings file is for.
async fn custom_input(app: &App, host: &HostClient, user: i64, console: &str, item: i64) -> CustomInput {
    if item == 0 && console.is_empty() {
        return CustomInput::default();
    }
    let (list, _) = core_options_for(app, host, user, console, item).await;
    CustomInput { offered: (!list.is_empty()).then_some(list) }
}

/// POST /games/settings/validate {document, console, item}
pub async fn do_validate(app: &App, host: &HostClient, who: &Who, body: &[u8]) -> Done {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        document: String,
        console: String,
        item: i64,
    }
    let b: B = read_json(body, MAX_CUSTOM_SIZE * 2, "this can't be read")?;
    let (console, item) = game_scope(host, &b.console, b.item).await.ok_or_else(|| Fail::not_found("not found"))?;
    let (layer, rep) = parse_custom(b.document.as_bytes(), &custom_input(app, host, who.id, &console, item).await);
    let mut out = json!({"ok": rep.ok(), "report": rep});
    if let Some(l) = layer {
        out["layer"] = json!(l);
    }
    Ok((200, out))
}

/// GET /games/{id}/core-options: what this game's core offers, what's chosen, and anything this
/// person has set that it won't take.
pub async fn do_core_options(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    let item = personal_game(host, crate::web::path_int(id, "id").map_err(|_| Fail::not_found("not found"))?).await?;
    let (n, console) = (item.id, item.console);
    let (list, core) = core_options_for(app, host, who.id, &console, n).await;
    let layers = game_layers(app, who.id, &console, n);
    let res = resolve(&named(&layers));
    let running: BTreeMap<String, String> =
        running_game(app, who.id, n).map(|s| s.core_options().into_iter().map(|o| (o.key, o.value)).collect()).unwrap_or_default();
    let ignored = check_options(&res.core_options, &list);
    Ok((
        200,
        json!({"core": core, "known": !list.is_empty(), "options": list, "values": res.core_options, "sources": res.core_sources,
            "running": running, "ignored": ignored, "controls": res.controls}),
    ))
}

async fn schema() -> Result<Response, Problem> {
    Ok(done(do_schema()))
}
async fn get_settings(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    Ok(done(do_get(&app, cx.host(), &Who::of(&app, &cx)?, &q).await))
}
async fn put_settings(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_put(&app, cx.host(), &Who::of(&app, &cx)?, &body).await))
}
async fn validate(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_validate(&app, cx.host(), &Who::of(&app, &cx)?, &body).await))
}
async fn core_options(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_core_options(&app, cx.host(), &Who::of(&app, &cx)?, &id).await))
}

/// Lays a person's settings, cheats and patches over the options a game starts with.
/// In safe mode nothing of the person's applies.
pub async fn apply_person_settings(
    app: &Arc<App>,
    host: &HostClient,
    who: &Who,
    game: &crate::gameitem::Game,
    o: &mut wittyplay_stream::Options,
    safe: bool,
) {
    let lim = game_limits(app, host).await;
    o.max_speed = lim.max_speed;
    o.safe_mode = safe;
    let kept = app.clone();
    o.on_core_options = Some(Arc::new(move |core: &str, list: &[wittyplay_ipc::CoreOption]| {
        keep_core_options(&kept, core, &list.iter().map(option_info).collect::<Vec<_>>());
    }));
    if safe {
        return;
    }
    let layers = game_layers(app, who.id, &o.console, game.id);
    let res = resolve(&named(&layers));
    o.control = Some(control_for(&res.values, lim));
    o.core_options = over_options(&o.core_options, &res.core_options);
    o.no_auto_save = res.values.get("states.autoSave") == Some(&Value::Bool(false));
    if let Ok(meta) = crate::personal::game_meta(app, who.id, game.id) {
        o.cheats = wittyplay_core::cheats::cheats_for_core(&meta.cheats);
    }
    let patched = super::patches::patch_rom(app, who.id, game.id, std::path::Path::new(&o.rom)).await;
    o.rom = patched.rom.to_string_lossy().into_owned();
    if let Some(dir) = patched.cleanup {
        let before = o.cleanup.take();
        o.cleanup = Some(Arc::new(move || {
            if let Some(b) = &before {
                b();
            }
            let _ = std::fs::remove_dir_all(&dir);
        }));
    }
    o.notices.extend(patched.notices);
}
