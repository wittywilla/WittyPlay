// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's controller layouts, per console: GET and PUT `/consoles/{console}/controls`
//! (Go's api/controls.go), and the picture behind the controller screen's settings that ride with
//! it (see background.rs).

use super::AppState;
use super::profiles::{active_profiles_for, game_profiles};
use crate::app::App;
use crate::common::{go_f64, read_json};
use crate::consoles::console_known;
use crate::gameitem::visible_game;
use crate::web::{Done, Fail, Who, done, first};
use bytes::Bytes;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};
use witty::host::HostClient;
use witty::web::{Path, Query, Response, Router, State, get};
use witty::{Cx, Problem};
use wittyplay_core::controls::{
    self, Binding, KIND_KEYBOARD, KIND_TOUCH, LANDSCAPE, MAX_CONTROL_SIZE, PORTRAIT, Placement, clean_control, default_gamepad_for,
    default_keyboard_for,
};
use wittyplay_core::profiles::default_options;
use wittyplay_file::ControlSet;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/consoles/{console}/controls", get(get_controls).put(put_control))
}

/// The kind of a layout: where everything sits while playing, per shape of device.
pub const KIND_LAYOUT: &str = "layout";

/// The shapes of device a layout is for.
pub const LAYOUT_SHAPES: &[&str] = &["phone-portrait", "phone-landscape", "tablet-portrait", "tablet-landscape", "desktop", "tv"];

/// How many layouts one account may keep per console.
pub const MAX_GAME_CONTROLS: i64 = 64;

static DEVICE_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9._-]{1,64}$").expect("pattern"));

fn touch_key(device: &str, orientation: &str) -> String {
    format!("{device}/{orientation}")
}

/// Everything a person saved for a console: kind, then key, then the stored JSON.
fn saved_controls(app: &App, user: i64, console: &str) -> Result<BTreeMap<String, BTreeMap<String, String>>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut st = c
        .prepare("SELECT kind, key, data FROM wittyplay_controls WHERE user_id = ? AND console = ?")
        .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let rows = st
        .query_map(params![user, console], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        .and_then(|r| r.collect::<Result<Vec<_>, _>>())
        .map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (k, key, data) in rows {
        out.entry(k).or_default().insert(key, data);
    }
    Ok(out)
}

fn raw(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or(Value::Null)
}

/// Puts player 1's gamepad and keyboard bindings from a `.wittyplay` over the defaults.
pub fn apply_file_controls(set: &ControlSet, gamepad: &mut BTreeMap<i32, Binding>, keyboard: &mut BTreeMap<i32, String>) {
    let Some(p) = set.player(1) else { return };
    for (t, v) in &p.gamepad {
        let id = wittyplay_file::target_id(t);
        if let Some(b) = wittyplay_file::parse_gamepad(v)
            && id >= 0
        {
            gamepad.insert(
                id,
                Binding {
                    button: b.button.map(|n| n as i32),
                    axis: b.axis.map(|n| n as i32),
                    hat: b.hat.map(|n| n as i32),
                    dir: b.dir,
                    rest: b.rest,
                },
            );
        }
    }
    for (t, code) in &p.keyboard {
        let id = wittyplay_file::target_id(t);
        if id >= 0 {
            keyboard.insert(id, code.clone());
        }
    }
}

/// GET /consoles/{console}/controls[?game=][&device=]: everything a client needs to draw and map a
/// console's controller: what the console has, the defaults, and what this person saved.
pub async fn do_get(app: &App, host: &HostClient, module: &HostClient, who: &Who, id: &str, q: &[(String, String)]) -> Done {
    if !console_known(id) {
        return Err(Fail::not_found("not found"));
    }
    let saved = saved_controls(app, who.id, id)?;
    let profiles = game_profiles(app, module, who.id).await?;
    let background = super::background::get_background(app, who.id)?;
    let mut game = 0;
    if let Some(g) = first(q, "game").and_then(|g| g.parse::<i64>().ok()).filter(|g| *g > 0)
        && visible_game(host, g).await.is_ok()
    {
        game = g;
    }
    let keyboard = saved.get(KIND_KEYBOARD).and_then(|m| m.get("")).map(|s| raw(s)).unwrap_or(Value::Null);
    let mut layouts = serde_json::Map::new();
    for (shape, l) in saved.get(KIND_LAYOUT).into_iter().flatten() {
        if LAYOUT_SHAPES.contains(&shape.as_str()) {
            layouts.insert(shape.clone(), raw(l));
        }
    }
    let mut touch = serde_json::Map::new();
    if let Some(device) = first(q, "device").filter(|d| DEVICE_RE.is_match(d)) {
        for o in [LANDSCAPE, PORTRAIT] {
            if let Some(l) = saved.get(KIND_TOUCH).and_then(|m| m.get(&touch_key(device, o))) {
                touch.insert(o.to_string(), raw(l));
            }
        }
    }
    // The defaults are WittyPlay's own, with what a .wittyplay gives over them.
    let mut gamepad_default = default_gamepad_for(id);
    let mut keyboard_default = default_keyboard_for(id);
    let file_controls = host_sidecar(app, game, id).await;
    if let Some(fc) = &file_controls {
        apply_file_controls(fc, &mut gamepad_default, &mut keyboard_default);
    }
    let by_key = |m: &BTreeMap<i32, Binding>| m.iter().map(|(k, v)| (k.to_string(), *v)).collect::<BTreeMap<_, _>>();
    Ok((
        200,
        json!({
            "console": id,
            "pad": controls::pad_for(id),
            "controls": controls::controls(id),
            "targets": controls::targets(id),
            "fromFile": file_controls,
            "defaults": {
                "gamepad": by_key(&gamepad_default),
                "keyboard": keyboard_default.iter().map(|(k, v)| (k.to_string(), v)).collect::<BTreeMap<_, _>>(),
                "remote": controls::default_remote().iter().map(|(k, v)| (k.to_string(), v)).collect::<BTreeMap<_, _>>(),
                "options": default_options(id),
                "touch": {LANDSCAPE: controls::default_touch(id, LANDSCAPE), PORTRAIT: controls::default_touch(id, PORTRAIT)},
            },
            "saved": {"keyboard": keyboard, "touch": touch, "layouts": layouts},
            "game": game,
            "profiles": active_profiles_for(&profiles, id, game),
            "background": background,
        }),
    ))
}

async fn host_sidecar(app: &App, game: i64, console: &str) -> Option<ControlSet> {
    if game == 0 {
        return None;
    }
    app.hooks.library.sidecar_controls(game, console).await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PutBody {
    kind: String,
    key: String,
    orientation: String,
    data: Value,
}

/// PUT /consoles/{console}/controls {kind, key, orientation, data}: saves one layout for the person
/// asking, or removes it when data is null. Everything is checked: a layout comes from a client.
pub fn do_put(app: &App, who: &Who, id: &str, body: &[u8]) -> Done {
    if !console_known(id) {
        return Err(Fail::not_found("not found"));
    }
    let b: PutBody = read_json(body, MAX_CONTROL_SIZE + 1024, "this layout can't be read")?;
    let key = match b.kind.as_str() {
        KIND_KEYBOARD => String::new(),
        KIND_TOUCH => {
            if !DEVICE_RE.is_match(&b.key) || (b.orientation != LANDSCAPE && b.orientation != PORTRAIT) {
                return Err(Fail::bad("a touch layout needs a device and an orientation"));
            }
            touch_key(&b.key, &b.orientation)
        }
        KIND_LAYOUT => {
            if !LAYOUT_SHAPES.contains(&b.key.as_str()) {
                return Err(Fail::bad(
                    "a layout is for a shape of device: phone-portrait, phone-landscape, tablet-portrait, tablet-landscape, desktop or tv",
                ));
            }
            b.key.clone()
        }
        _ => return Err(Fail::bad("unknown kind of layout")),
    };
    let clean = if b.data.is_null() {
        None
    } else {
        let data = serde_json::to_vec(&b.data).unwrap_or_default();
        Some(
            if b.kind == KIND_LAYOUT { clean_layout(&control_keys(id), &data) } else { clean_control(id, &b.kind, &data) }
                .map_err(Fail::bad)?,
        )
    };
    set_game_control(app, who.id, id, &b.kind, &key, clean.as_deref())?;
    tracing::debug!(cat = "games", kind = %b.kind, console = %id, removed = clean.is_none(), "control layout saved");
    Ok((200, json!({"ok": true})))
}

fn set_game_control(app: &App, user: i64, console: &str, kind: &str, key: &str, data: Option<&str>) -> Result<(), Fail> {
    let db = app.db()?;
    let c = db.lock();
    let fail = |e: rusqlite::Error| {
        tracing::warn!(cat = "games", kind, console, err = %e, "could not save a control layout");
        Fail::new(500, "PLAY500", e.to_string())
    };
    let Some(data) = data else {
        c.execute(
            "DELETE FROM wittyplay_controls WHERE user_id = ? AND console = ? AND kind = ? AND key = ?",
            params![user, console, kind, key],
        )
        .map_err(fail)?;
        return Ok(());
    };
    let n: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM wittyplay_controls WHERE user_id = ? AND console = ? AND NOT (kind = ? AND key = ?)",
            params![user, console, kind, key],
            |r| r.get(0),
        )
        .map_err(fail)?;
    if n >= MAX_GAME_CONTROLS {
        return Err(Fail::new(409, "PLAY409", "too many saved layouts for this console; reset one first"));
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    c.execute(
        "INSERT INTO wittyplay_controls(user_id, console, kind, key, data, updated_at) VALUES(?,?,?,?,?,?)
         ON CONFLICT(user_id, console, kind, key) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        params![user, console, kind, key, data, now],
    )
    .map_err(fail)?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Spot {
    #[serde(serialize_with = "go_f64")]
    x: f64,
    #[serde(serialize_with = "go_f64")]
    y: f64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Screen {
    #[serde(serialize_with = "go_f64")]
    x: f64,
    #[serde(serialize_with = "go_f64")]
    y: f64,
    #[serde(serialize_with = "go_f64")]
    size: f64,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct SavedLayout {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    controls: BTreeMap<String, Placement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    menu: Option<Spot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    touchbar: Option<Spot>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    screens: Vec<Screen>,
    #[serde(rename = "faceTogether", skip_serializing_if = "Option::is_none")]
    face_together: Option<bool>,
    #[serde(rename = "screensTogether", skip_serializing_if = "Option::is_none")]
    screens_together: Option<bool>,
}

/// Checks a layout someone wants to keep, given the console's controls by key, and returns it in
/// the one form stored. It comes from a client, so nothing in it is taken on trust.
pub fn clean_layout(controls: &BTreeSet<String>, data: &[u8]) -> Result<String, String> {
    if data.len() > MAX_CONTROL_SIZE {
        return Err("this layout is too large".into());
    }
    let l: SavedLayout = serde_json::from_slice(data).map_err(|_| "this layout can't be read".to_string())?;
    let within = |v: f64, lo: f64, hi: f64| (lo..=hi).contains(&v);
    for (k, p) in &l.controls {
        if !controls.contains(k) {
            return Err(format!("this console has no control {k:?}"));
        }
        if !within(p.x, 0.0, 1.0) || !within(p.y, 0.0, 1.0) || !within(p.size, 0.05, 0.6) || !within(p.opacity, 0.1, 1.0) {
            return Err(format!("{k} is out of range"));
        }
    }
    for (name, s) in [("the menu button", &l.menu), ("the shortcuts bar", &l.touchbar)] {
        if let Some(s) = s
            && (!within(s.x, 0.0, 1.0) || !within(s.y, 0.0, 1.0))
        {
            return Err(format!("{name} is off the screen"));
        }
    }
    if l.screens.len() > 2 {
        return Err("a layout places one picture, or two screens".into());
    }
    if l.screens.iter().any(|s| !within(s.x, 0.0, 1.0) || !within(s.y, 0.0, 1.0) || !within(s.size, 0.1, 1.0)) {
        return Err("a screen is out of range".into());
    }
    serde_json::to_string(&l).map_err(|e| e.to_string())
}

/// The keys of a console's on-screen controls.
pub fn control_keys(console: &str) -> BTreeSet<String> {
    controls::controls(console).into_iter().map(|c| c.key).collect()
}

async fn get_controls(
    State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    Ok(done(do_get(&app, cx.host(), cx.host_as_module(), &who, &id, &q).await))
}

async fn put_control(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    Ok(done(do_put(&app, &who, &id, &body)))
}
