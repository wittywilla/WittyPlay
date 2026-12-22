// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How games look, sound and play, as rows any app can change: `wittyplay.playSettings` (one group of the settings)
//! and `wittyplay.coreOptions` (what a core offers of its own). With a game (`item`) they are for that game alone,
//! with a console for its games, and with neither for everything the person plays; `for` as `server` is what everyone
//! starts with, which is an administrator's. Each row says what applies now and, when it was changed here, takes the
//! change back.

use super::{Ctx, Row, button, cmd_with, item, switch};
use crate::api::bezels::game_bezels;
use crate::api::options::{core_options_for, game_layers, game_scope, named};
use crate::web::Fail;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use wittyplay_core::settings::{
    BUILTIN_PRESETS, GROUP_DISPLAY, KIND_BEZEL, KIND_CHOICE, KIND_COLOR, KIND_TOGGLE, LEVEL_BUILTIN, LEVEL_CONSOLE, LEVEL_GAME,
    LEVEL_PERSON, LEVEL_SERVER, LEVEL_SERVER_CONSOLE, Layer, Resolved, SETTINGS, Setting, resolve,
};

/// The level a page changes, and what applies there.
struct Shown {
    level: &'static str,
    /// What the commands are about: the game, the console, or `all`.
    about: String,
    console: String,
    game: i64,
    now: Resolved,
    own: Layer,
}

/// Works out the level a page is about; `None` when it isn't the person's to see.
async fn shown(c: &Ctx<'_>) -> Option<Shown> {
    let server = c.ask.str("for") == "server";
    if server && !c.who.admin {
        return None;
    }
    let (console, game) = game_scope(c.host, &c.ask.str("console"), if server { 0 } else { c.ask.int("item") }).await?;
    if c.ask.int("item") == 0 && !c.ask.str("item").is_empty() {
        return None;
    }
    let (level, about) = match (server, game, console.is_empty()) {
        (true, _, true) => (LEVEL_SERVER, "all".to_string()),
        (true, _, false) => (LEVEL_SERVER_CONSOLE, console.clone()),
        (false, 0, true) => (LEVEL_PERSON, "all".to_string()),
        (false, 0, false) => (LEVEL_CONSOLE, console.clone()),
        (false, id, _) => (LEVEL_GAME, id.to_string()),
    };
    let mut layers = game_layers(c.app, c.who.id, &console, game);
    // Only what applies at this level: a person's own choices aren't what everyone starts with.
    let end = layers.iter().position(|(l, _)| *l == level).map_or(layers.len(), |n| n + 1);
    layers.truncate(end);
    let own = layers.last().map(|(_, l)| l.clone()).unwrap_or_default();
    Some(Shown { level, about, console, game, now: resolve(&named(&layers)), own })
}

/// Where a value comes from, when it isn't from here.
fn from_words(source: &str) -> &'static str {
    match source {
        LEVEL_SERVER | LEVEL_SERVER_CONSOLE => "Set for everyone on this server.",
        LEVEL_PERSON => "From your settings for every game.",
        LEVEL_CONSOLE => "From your settings for this console.",
        _ => "",
    }
}

/// Answers one group of the settings.
pub async fn settings(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let Some(at) = shown(c).await else { return Ok(vec![]) };
    let group = c.ask.str("group");
    let mut out = vec![];
    if group == GROUP_DISPLAY {
        out.push(looks(&at));
    }
    let bezels = if group == GROUP_DISPLAY && !at.level.starts_with(LEVEL_SERVER) { game_bezels(c.app, c.who.id)? } else { vec![] };
    for s in SETTINGS.iter().filter(|s| s.group == group && !(c.who.web && s.key == "controller.lights")) {
        let value = &at.now.values[&s.key];
        let control = if s.kind == KIND_BEZEL {
            if bezels.is_empty() {
                continue; // no picture to choose: they are brought in below
            }
            let mut options = vec![json!({"value": "0", "label": "None"})];
            options.extend(bezels.iter().map(|b| json!({"value": b.id.to_string(), "label": b.name})));
            json!({"type": "select", "value": (value.as_f64().unwrap_or(0.0) as i64).to_string(), "options": options})
        } else {
            control_of(s, value)
        };
        let here = at.own.values.contains_key(&s.key);
        out.push(row(&at, "wittyplay:setting.set", &s.key, title_of(s), &[&s.help, &s.caution], &at.now.sources[&s.key], here, control));
    }
    if !at.own.is_empty() {
        let what = match at.level {
            LEVEL_GAME => "Go back to how your other games play",
            LEVEL_CONSOLE => "Go back to how your other consoles play",
            _ => "Go back to how it was",
        };
        let mut a = cmd_with("wittyplay:setting.reset", &at.about, json!({"level": at.level}));
        a["confirm"] = json!("Forget everything changed here, on every tab?");
        out.push(item("reset", "view", what).icon("history").sub("Forgets every change made here, on every tab.").action(a).done());
    }
    Ok(out)
}

/// A setting's name with the part of the page it belongs to, where names alone would be mistaken for each other.
fn title_of(s: &Setting) -> String {
    match s.section.as_str() {
        "Controller" | "Keyboard" | "Touch" => format!("{}: {}", s.section, s.label),
        "What to show" => format!("Show: {}", s.label.to_lowercase()),
        _ => s.label.clone(),
    }
}

/// One row: what it is, what applies now, and a way back when it was changed here.
#[allow(clippy::too_many_arguments)]
fn row(at: &Shown, op: &str, key: &str, title: String, words: &[&str], source: &str, here: bool, control: Value) -> Row {
    let which = json!({"level": at.level, "key": key});
    let from = if here || source == LEVEL_BUILTIN { "" } else { from_words(source) };
    let sub: Vec<&str> = words.iter().copied().chain([from]).filter(|w| !w.is_empty()).collect();
    let mut it =
        item(format!("set-{key}"), "view", title).sub(sub.join(" ")).control(control).action(cmd_with(op, &at.about, which.clone()));
    if here {
        let mut back = which;
        back["clear"] = json!(true);
        it = it.badge("Changed here").actions(vec![button("back", "Use the usual", "x", cmd_with(op, &at.about, back))]);
    }
    it.done()
}

/// The control of a setting, by its kind.
fn control_of(s: &Setting, value: &Value) -> Value {
    match s.kind.as_str() {
        KIND_TOGGLE => switch("", value.as_bool().unwrap_or(false)),
        KIND_CHOICE => json!({"type": "select", "value": value,
            "options": s.choices.iter().map(|c| json!({"value": c.value, "label": c.label})).collect::<Vec<_>>()}),
        KIND_COLOR => json!({"type": "colour", "value": value}),
        _ => json!({"type": "slider", "value": value, "min": s.min, "max": s.max, "step": s.step, "unit": s.unit}),
    }
}

/// Whole looks to start from: each sets several of the picture's settings at once.
fn looks(at: &Shown) -> Row {
    let on = BUILTIN_PRESETS.iter().find(|p| p.values.iter().all(|(k, v)| same(at.now.values.get(k), v)));
    let mut options: Vec<Value> = BUILTIN_PRESETS.iter().map(|p| json!({"value": p.name, "label": p.name})).collect();
    if on.is_none() {
        options.insert(0, json!({"value": "", "label": "Your own"}));
    }
    let words = on.map_or("Sets the picture’s effects in one go. Change any of them after.", |p| p.description.as_str());
    item("look", "view", "Look")
        .icon("sparkles")
        .sub(words)
        .control(json!({"type": "select", "value": on.map_or("", |p| p.name.as_str()), "options": options}))
        .action(cmd_with("wittyplay:setting.look", &at.about, json!({"level": at.level})))
        .done()
}

/// Whether two values are the same, a number however it is written.
fn same(a: Option<&Value>, b: &Value) -> bool {
    match (a.and_then(Value::as_f64), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == Some(b),
    }
}

/// Answers what the core itself offers.
pub async fn core(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let Some(at) = shown(c).await else { return Ok(vec![]) };
    if at.console.is_empty() {
        return Ok(vec![]);
    }
    let (list, core) = core_options_for(c.app, c.host, c.who.id, &at.console, at.game).await;
    let usual = |o: &str| at.now.core_sources.get(o).map_or(LEVEL_BUILTIN, String::as_str).to_string();
    let mut out: Vec<Row> = list
        .iter()
        .filter(|o| !o.hidden && o.choices.len() > 1)
        .map(|o| {
            let value = at.now.core_options.get(&o.key).unwrap_or(&o.default);
            let label = |n: usize, v: &String| o.labels.get(n).filter(|l| !l.is_empty()).unwrap_or(v).clone();
            let options: Vec<Value> = o.choices.iter().enumerate().map(|(n, v)| json!({"value": v, "label": label(n, v)})).collect();
            let control = json!({"type": "select", "value": value, "options": options});
            let here = at.own.core_options.contains_key(&o.key);
            let title = if o.label.is_empty() { o.key.clone() } else { o.label.clone() };
            row(&at, "wittyplay:option.set", &o.key, title, &[&o.info], &usual(&o.key), here, control)
        })
        .collect();
    if out.is_empty() && !core.is_empty() {
        out.push(
            item("none", "view", "This core hasn’t said what it offers")
                .icon("info")
                .sub("Its own options show here once one of its games has been played.")
                .done(),
        );
    }
    Ok(out)
}

/// The settings a look sets, by its name.
pub fn look(name: &str) -> Option<&'static BTreeMap<String, Value>> {
    BUILTIN_PRESETS.iter().find(|p| p.name == name).map(|p| &p.values)
}
