// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Standalone emulators, as rows any app can use: the list with one page for each (`wittyplay.storeEmulators`), how
//! they run on this server (`wittyplay.emulatorHost`), the programs an administrator added themselves
//! (`wittyplay.emulatorPrograms`), and each emulator's own settings (`wittyplay.emulatorSettings`), which a person also
//! has for themselves and for one game.
//!
//! Everything asks the same functions as the module's routes (`api/docker.rs`), so a page shows and changes no more
//! than they allow.

use super::online::{console_short, query_escape};
use super::store::percent;
use super::{Ctx, Item, Row, button, cmd, cmd_confirm, cmd_with, item, nav, nav_layer, switch};
use crate::api::docker;
use crate::play::docker::catalog::CatalogEntry;
use crate::web::Fail;
use serde_json::{Map, Value, json};
use wittyplay_emulators::Own;
use wittyplay_emulators::settings::{SCOPE_ADMIN, SCOPE_GAME, SCOPE_USER};

/// How often a page asks again while something is being installed or played.
pub const AGAIN: i64 = 3;

const ONE: &str = "/page/wittyplay-store-emulator";
const PROGRAM: &str = "/page/wittyplay-emulator-program";
const OPTIONS: &str = "/page/wittyplay-emulator-options";

/// Settings that mean something only to a container.
const CONTAINER_ONLY: [&str; 5] = ["docker.network", "docker.internal", "docker.publishLoopback", "docker.gpu", "docker.images"];

/// The rows of one of these sources.
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    match name {
        "wittyplay.storeEmulators" => {
            let entries = entries(c).await?;
            let one = c.ask.str("emulator");
            Ok(if one.is_empty() {
                list(c, &entries)
            } else {
                entries.iter().find(|e| e.id == one).map(|e| about(c, e)).unwrap_or_default()
            })
        }
        "wittyplay.emulatorHost" => match c.ask.str("show").as_str() {
            "settings" => host_settings(c),
            "playing" => playing(c).await,
            _ => status(c).await,
        },
        "wittyplay.emulatorPrograms" => programs(c),
        _ => settings(c).await,
    }
}

/// Whether rows say that something is still going on, so the page asks again by itself.
pub fn under_way(rows: &[Row]) -> bool {
    rows.iter().any(|r| {
        let word = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("");
        word("id").starts_with("cancel-")
            || word("id").starts_with("playing-")
            || word("trailing").ends_with('%')
            || word("trailing") == "Installing"
    })
}

async fn entries(c: &Ctx<'_>) -> Result<Vec<CatalogEntry>, Fail> {
    let d = c.app.play.docker(c.app)?;
    // The runtime says what machine it is, so the list says what fits it. The list stands without it.
    let _ = d.runtime().await;
    d.catalog().map_err(|e| Fail::new(500, "PLAY500", e))
}

fn known(s: &str) -> &str {
    if s.trim().is_empty() { "not known" } else { s }
}

/// How big a download is, to start a row's line, when known.
pub fn size_words(n: i64) -> String {
    if n <= 0 { String::new() } else { format!("A {} MB download. ", (n >> 20).max(1)) }
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

// ---------------------------------------------------------------- the list

/// How an emulator stands, for a row's end.
fn standing(e: &CatalogEntry) -> String {
    match (e.job.as_ref().map(|j| (j.state.as_str(), j)), &e.installed) {
        (Some(("running", j)), _) if !j.phase.is_empty() && j.phase != "downloading" => "Installing".into(),
        (Some(("running", j)), _) => percent(j.got, j.total),
        (Some(("failed", _)), _) => "Didn't install".into(),
        (_, Some(_)) if e.update_available => format!("Update to {}", e.version),
        (_, Some(_)) if !e.runnable && !e.why_not.is_empty() => "Can't run yet".into(),
        (_, Some(v)) if v.version.is_empty() => "Installed".into(),
        (_, Some(v)) => format!("Installed {}", v.version),
        (_, None) if e.manual.is_some() => "Add it yourself".into(),
        (_, None) if !e.installable => "Can't install here".into(),
        _ => "Not installed".into(),
    }
}

fn is_running(e: &CatalogEntry) -> bool {
    e.job.as_ref().is_some_and(|j| j.state == "running")
}

/// The consoles an emulator plays, in a line.
fn plays(c: &Ctx<'_>, systems: &[String]) -> String {
    let names: Vec<String> = systems.iter().map(|s| console_short(c, s)).collect();
    if names.is_empty() { String::new() } else { format!("Plays {}.", names.join(", ")) }
}

fn badges(e: &CatalogEntry) -> Vec<&'static str> {
    let all = [(e.experimental, "Experimental"), (e.non_commercial, "Non-commercial license"), (e.needs_bios, "Needs a BIOS file")];
    all.into_iter().filter(|(on, _)| *on).map(|(_, w)| w).collect()
}

/// A row for each emulator, opening its page, then the ways to how they run and to an administrator's own programs.
pub fn list(c: &Ctx<'_>, entries: &[CatalogEntry]) -> Vec<Row> {
    let mut out: Vec<Row> = entries
        .iter()
        .map(|e| {
            item(format!("emulator-{}", e.id), "view", &e.name)
                .icon("game")
                .sub(format!("{} License: {}.", plays(c, &e.systems), known(&e.license)).trim())
                .trailing(standing(e))
                .badges(badges(e))
                .action(nav(format!("{ONE}?item={}&name={}", e.id, query_escape(&e.name))))
                .done()
        })
        .collect();
    out.push(
        item("host", "view", "How emulators run")
            .icon("settings")
            .sub("Turn them on, choose where they run and what they may use, and see what is being played.")
            .action(nav("/page/wittyplay-emulators"))
            .done(),
    );
    out.push(
        item("programs", "view", "Your own emulator programs")
            .icon("plug")
            .sub("Emulators you installed on this server yourself, run in the same sandbox.")
            .action(nav("/page/wittyplay-emulator-programs"))
            .done(),
    );
    out
}

// ---------------------------------------------------------------- one emulator

fn needs(e: &CatalogEntry) -> String {
    let r = &e.requires;
    let mut words = vec![];
    if r.memory_mb > 0 {
        words.push(if r.memory_mb >= 1024 {
            format!("{} GB of memory", r.memory_mb / 1024)
        } else {
            format!("{} MB of memory", r.memory_mb)
        });
    }
    if r.cpus > 0.0 {
        words.push(format!("{} processor {}", r.cpus, if r.cpus == 1.0 { "thread" } else { "threads" }));
    }
    if r.gpu {
        words.push("a graphics card".into());
    }
    if words.is_empty() { String::new() } else { format!("Needs {}.", words.join(", ")) }
}

/// One emulator: what it is and how it stands, what can be done with it, its firmware, its licence and its settings.
pub fn about(c: &Ctx<'_>, e: &CatalogEntry) -> Vec<Row> {
    let mut words = vec![plays(c, &e.systems), needs(e)];
    if let Some(j) = e.job.as_ref().filter(|j| j.state == "failed") {
        words.push(j.error.clone());
    }
    if e.installed.is_none() && !e.installable && e.manual.is_none() && !e.why.is_empty() {
        words.push(format!("{}.", upper_first(e.why.trim_end_matches('.'))));
    }
    if e.installed.is_some() {
        words.push(e.why_not.clone());
    }
    words.retain(|w| !w.is_empty());
    let mut out = vec![
        item(format!("emulator-{}", e.id), "view", &e.name)
            .icon("game")
            .sub(words.join(" "))
            .trailing(standing(e))
            .badges(badges(e))
            .done(),
    ];
    let row = |what: &str, title: String| item(format!("{what}-{}", e.id), "view", title);
    if is_running(e) {
        out.push(
            row("cancel", format!("Stop installing {}", e.name)).icon("warning").action(cmd("wittyplay:emulator.cancel", &e.id)).done(),
        );
    } else {
        out.extend(install_rows(e, &row));
    }
    for (n, b) in e.bios.iter().enumerate() {
        out.push(
            item(format!("bios-{n}"), "view", format!("BIOS: {}", b.name))
                .icon(if b.present { "check" } else { "info" })
                .trailing(if b.present { "Found" } else { "Not found yet" })
                .sub(b.note.clone())
                .done(),
        );
    }
    let external = |id: &str, title: &str, sub: &str, url: &str| {
        item(id, "view", title).icon("info").sub(sub).trailing("Opens a web page").action(json!({"type": "external", "url": url})).done()
    };
    if !e.license_url.is_empty() {
        out.push(external("licence", &format!("License: {}", known(&e.license)), "Read it on its authors’ own page.", &e.license_url));
    }
    if !e.upstream.is_empty() {
        out.push(external("project", "Its project", "Its authors’ own page.", &e.upstream));
    }
    if e.installed.is_some() {
        out.push(
            row("settings", "Its settings, for everyone".into())
                .icon("settings")
                .sub("What everyone starts with. Each person can change most of them for themselves.")
                .action(nav(format!("/page/wittyplay-emulator-defaults?item={}&name={}", e.id, query_escape(&e.name))))
                .done(),
        );
    }
    out
}

/// What can be done with an emulator that isn't being installed now.
fn install_rows(e: &CatalogEntry, row: &dyn Fn(&str, String) -> Item) -> Vec<Row> {
    let mut out = vec![];
    let mut install = cmd_with("wittyplay:emulator.install", &e.id, json!({"license": e.license}));
    let terms = wittyplay_core::terms::emulator_terms(&e.name, &e.upstream, &e.license, e.non_commercial);
    install["confirm"] = json!(format!("{} Download it?", terms.text));
    if let Some(m) = &e.manual {
        out.push(
            row("get", format!("Get {} from its own project", e.name))
                .icon("download")
                .sub(format!("It is never downloaded for you: install it on this server yourself, then add it here. {}", m.notes).trim())
                .trailing("Opens a web page")
                .action(json!({"type": "external", "url": m.download}))
                .done(),
        );
        out.push(
            row("program", "Or say where it is".into())
                .sub("The program file on this server.")
                .control(json!({"type": "path", "value": "", "pick": "file"}))
                .action(cmd("wittyplay:emulator.add", &e.id))
                .done(),
        );
        out.push(
            row("find", if e.installed.is_some() { "Look for it again".into() } else { "Look for it on this server".into() })
                .icon("search")
                .sub("Looks where it is usually installed, and in WittyPlay’s own folder for it.")
                .action(cmd("wittyplay:emulator.add", &e.id))
                .done(),
        );
    } else if e.installable && e.installed.is_none() {
        out.push(
            row("install", format!("Download {}", e.name))
                .icon("download")
                .sub(format!(
                    "{}It is its authors' work, under its own license, and runs as a separate program. No games or BIOS files come with it.",
                    size_words(e.download_bytes)
                ))
                .action(install)
                .done(),
        );
    } else if e.installable && e.update_available {
        out.push(
            row("update", format!("Update to {}", e.version))
                .icon("download")
                .sub(format!("{}Its settings and saves stay.", size_words(e.download_bytes)))
                .action(install)
                .done(),
        );
    }
    if e.installed.is_some() {
        let (title, words, ask) = if e.manual.is_some() {
            ("Forget", "The program stays where you installed it, and so do saves.", "This server stops using it. You can add it again.")
        } else {
            ("Remove", "Saves stay. Install it again any time.", "The emulator is taken off this server. Games, saves and BIOS files stay.")
        };
        out.push(
            row("remove", format!("{title} {}", e.name))
                .icon("warning")
                .sub(words)
                .action(cmd_confirm("wittyplay:emulator.remove", &e.id, ask))
                .done(),
        );
    }
    out
}

// ---------------------------------------------------------------- how they run

fn check_icon(state: &str) -> &'static str {
    match state {
        "ok" => "check",
        "off" => "info",
        _ => "warning",
    }
}

/// Whether emulators can run here, and everything that was looked at.
async fn status(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let who = c.asker();
    let (_, st) = docker::do_status(c.app, &who).await?;
    let (_, all) = docker::do_diagnostics(c.app, &who).await?;
    let on = st["enabled"] == json!(true);
    let runs = match st["runtime"].as_str() {
        Some("host") => "On this server's own desktop, boxed in by its own sandbox.",
        Some("local") => "In this server's own sandbox, without containers.",
        _ => "In containers.",
    };
    let mut out = vec![
        item("on", "view", "Standalone emulators")
            .icon(if on { "check" } else { "info" })
            .sub(format!("{runs} {}", st["error"].as_str().unwrap_or("")).trim())
            .trailing(if on { "On" } else { "Off" })
            .done(),
    ];
    for k in all["checks"].as_array().into_iter().flatten().filter(|k| k["id"] != "enabled") {
        let state = k["state"].as_str().unwrap_or("");
        out.push(
            item(format!("check-{}", k["id"].as_str().unwrap_or("")), "view", k["label"].as_str().unwrap_or(""))
                .icon(check_icon(state))
                .sub(k["detail"].as_str().unwrap_or(""))
                .trailing(match state {
                    "ok" => "Fine",
                    "warn" => "Worth a look",
                    "fail" => "Not working",
                    _ => "Off",
                })
                .done(),
        );
    }
    Ok(out)
}

/// What emulators may use and where they run: each row is kept as it is changed.
fn host_settings(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let (_, v) = docker::do_get_settings(c.app, &c.asker())?;
    let now = v["settings"].as_object().cloned().unwrap_or_default();
    let runtime = now.get("docker.runtime").and_then(Value::as_str).unwrap_or("docker");
    let mut out = vec![];
    for f in v["schema"].as_array().into_iter().flatten() {
        let key = f["key"].as_str().unwrap_or("");
        if runtime != "docker" && CONTAINER_ONLY.contains(&key) {
            continue;
        }
        let change = |more: Value| cmd_with("wittyplay:emulators.set", "", with(json!({"key": key}), more));
        out.extend(field_rows(f, now.get(key), None, &change));
    }
    Ok(out)
}

/// The games being played in a standalone emulator now.
async fn playing(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let (_, v) = docker::with_names(c.module, docker::do_list_sessions(c.app, &c.asker())).await?;
    let mut out = vec![];
    for s in v.as_array().into_iter().flatten() {
        let word = |k: &str| s[k].as_str().unwrap_or("");
        let whose = if s["mine"] == json!(true) { "You" } else { s["userName"].as_str().filter(|n| !n.is_empty()).unwrap_or("Someone") };
        let title = if word("title").is_empty() { word("name") } else { word("title") };
        out.push(
            item(format!("playing-{}", word("id")), "view", title)
                .icon("play")
                .sub(format!("{whose}, with {}. Choose it to stop the game.", word("name")))
                .trailing(if word("state") == "paused" { "Paused" } else { "Playing" })
                .action(cmd_confirm("wittyplay:emulatorGame.stop", word("id"), "Stop this game? Anything it hasn't saved itself is lost."))
                .done(),
        );
    }
    if out.is_empty() {
        out.push(item("none", "view", "Nothing is being played in one now").icon("info").done());
    }
    Ok(out)
}

// ---------------------------------------------------------------- an administrator's own programs

/// Writes a command line as one text: what [`split_line`] reads back.
pub fn join_line(args: &[String]) -> String {
    let quoted = |a: &String| match a {
        a if a.is_empty() || a.contains(char::is_whitespace) || a.contains('"') => format!("'{a}'"),
        a if a.contains('\'') => format!("\"{a}\""),
        a => a.clone(),
    };
    args.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

/// Reads a command line: words with spaces between, or in quotes.
pub fn split_line(line: &str) -> Vec<String> {
    let (mut out, mut word, mut quote, mut any) = (vec![], String::new(), None, false);
    for ch in line.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => word.push(ch),
            None if ch == '"' || ch == '\'' => (quote, any) = (Some(ch), true),
            None if ch.is_whitespace() => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            None => word.push(ch),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The programs an administrator added, or the fields of one of them (or of a new one) for the page's form.
fn programs(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let (_, v) = docker::do_get_own(c.app, &c.asker())?;
    let all: Vec<Own> = serde_json::from_value(v["own"].clone()).unwrap_or_default();
    if c.ask.str("show") == "form" {
        let id = c.ask.str("program");
        return Ok(match all.iter().find(|p| p.id == id) {
            Some(p) => program_form(p),
            None if id.is_empty() => program_form(&Own::default()),
            None => vec![],
        });
    }
    let mut out: Vec<Row> = all
        .iter()
        .map(|p| {
            let to = format!("{PROGRAM}?item={}&name={}", p.id, query_escape(&p.name));
            item(&p.id, "view", &p.name)
                .icon("plug")
                .sub(format!("{} {}", plays(c, &p.systems), p.program.display()))
                .action(nav_layer(to))
                .actions(vec![button(
                    "remove",
                    "Remove",
                    "x",
                    cmd_confirm(
                        "wittyplay:emulatorProgram.remove",
                        &p.id,
                        "Remove it? The program stays where it is, and people's settings for it are kept.",
                    ),
                )])
                .done()
        })
        .collect();
    if (all.len() as i64) < v["max"].as_i64().unwrap_or(0) {
        out.push(
            item("add", "view", "Add a program")
                .icon("plus")
                .sub("An emulator already on this server: from your system's packages, or one WittyPlay doesn't list.")
                .action(nav_layer(format!("{PROGRAM}?name=Add%20a%20program")))
                .done(),
        );
    }
    Ok(out)
}

fn program_form(p: &Own) -> Vec<Row> {
    let field = |name: &str, value: String, hint: &str, most: usize| json!({"type": "field", "name": name, "value": value, "placeholder": hint, "maxLength": most});
    let mut name = field("name", p.name.clone(), "What people see", 60);
    name["required"] = json!(true);
    let mut like = vec![json!({"value": "", "label": "None of these"})];
    if let Ok(m) = wittyplay_emulators::builtin() {
        like.extend(m.emulators.iter().map(|e| json!({"value": e.id, "label": e.name})));
    }
    let mut out = vec![
        item("name", "view", "Name").control(name).done(),
        item("program", "view", "The program")
            .sub("The program file on this server.")
            .control(json!({"type": "path", "name": "program", "value": p.program.display().to_string(), "pick": "file", "required": true}))
            .done(),
        item("like", "view", "A build of")
            .sub("When it is one WittyPlay knows, from another source: its settings and controllers are set up the same way.")
            .control(json!({"type": "select", "name": "like", "value": p.like, "options": like}))
            .done(),
        item("args", "view", "Its command line")
            .sub("What comes after the program. {game} is the game's file, {config} the folder its settings go in, {bios} the BIOS folder. Without {game}, the game goes last.")
            .control(field("args", join_line(&p.args), "--fullscreen {game}", 4000))
            .done(),
    ];
    let mut consoles: Vec<_> =
        wittyplay_core::consoles::all().iter().filter(|k| !k.hidden).map(|k| (k.id.clone(), k.name.clone())).collect();
    consoles.sort_by_key(|(id, _)| !p.systems.contains(id));
    out.extend(consoles.iter().map(|(id, name)| {
        item(format!("console-{id}"), "view", format!("Plays {name}"))
            .control(switch(&format!("console.{id}"), p.systems.contains(id)))
            .done()
    }));
    out
}

// ---------------------------------------------------------------- an emulator's settings

/// An emulator's settings at one level: for everyone (`for` as `server`, an administrator's), for one game (`game`), or
/// for everything the person plays with it. With no `group`, the ones every emulator has, then a row for each of its
/// own groups; with `query`, those whose names hold it. A page has no name for the group, so `item` is the emulator's id
/// with the group after a `~`.
async fn settings(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let server = c.ask.str("for") == "server";
    if server && !c.who.admin {
        return Ok(vec![]);
    }
    let asked = c.ask.str("item");
    let (id, group) = asked.split_once('~').map_or((asked.clone(), String::new()), |(id, g)| (id.into(), g.into()));
    let mut game = 0;
    if !server && !c.ask.str("game").is_empty() {
        // A game the person may not open has no settings to show.
        let Some(at) = crate::api::options::game_scope(c.host, "", c.ask.int("game")).await.filter(|(_, g)| *g > 0) else {
            return Ok(vec![]);
        };
        game = at.1;
    }
    let (_, v) = match docker::do_get_emulator_settings(c.app, &c.asker(), &id, Some(&game.to_string())) {
        Err(f) if f.status == 404 => return Ok(vec![]),
        done => done?,
    };
    let (scope, layer) = match (server, game) {
        (true, _) => (SCOPE_ADMIN, "admin"),
        (_, 0) => (SCOPE_USER, "user"),
        _ => (SCOPE_GAME, "game"),
    };
    let empty = Map::new();
    let own = v[layer].as_object().unwrap_or(&empty);
    let schema: Vec<&Value> = v["schema"].as_array().into_iter().flatten().filter(|s| server || s["scope"] != SCOPE_ADMIN).collect();
    let group_of = |s: &Value| s["group"].as_str().unwrap_or("").to_string();
    // What is typed in the page's search box, or the link's own query.
    let typed = c.ask.params.get("filter").and_then(|f| f.get("search")).and_then(Value::as_str).unwrap_or("").to_string();
    let find = if typed.is_empty() { c.ask.str("query") } else { typed }.trim().to_lowercase();
    let shown = schema.iter().filter(|s| {
        if find.is_empty() {
            return group_of(s) == group;
        }
        [s["label"].as_str(), s["group"].as_str(), s["key"].as_str()].into_iter().flatten().any(|w| w.to_lowercase().contains(&find))
    });
    let (plain, advanced): (Vec<&&Value>, Vec<&&Value>) = shown.partition(|s| s["advanced"] != json!(true));
    let mut out = vec![];
    for s in plain.into_iter().chain(advanced) {
        let key = s["key"].as_str().unwrap_or("");
        let change =
            |more: Value| cmd_with("wittyplay:emulator.setting", &id, with(json!({"scope": scope, "game": game, "key": key}), more));
        let mut rows = field_rows(s, v["effective"].get(key), Some(own.get(key).unwrap_or(&Value::Null)), &change);
        if s["advanced"] == json!(true) {
            rows.iter_mut().for_each(|r| add_badge(r, "Advanced"));
        }
        out.append(&mut rows);
    }
    if group.is_empty() && find.is_empty() {
        let mut seen: Vec<(String, usize)> = vec![];
        for s in &schema {
            let g = group_of(s);
            match seen.iter_mut().find(|(n, _)| *n == g) {
                Some((_, n)) => *n += 1,
                None => seen.push((g, 1)),
            }
        }
        let page = if server { "/page/wittyplay-emulator-defaults" } else { OPTIONS };
        for (g, n) in seen.iter().filter(|(g, _)| !g.is_empty()) {
            let of = if game > 0 { format!("&of={game}") } else { String::new() };
            out.push(
                item(format!("group-{g}"), "view", g)
                    .icon("settings")
                    .trailing(format!("{n} {}", super::plural(*n as i64, "setting", "settings")))
                    .action(nav(format!("{page}?item={id}~{0}{of}&name={0}", query_escape(g))))
                    .done(),
            );
        }
    }
    Ok(out)
}

fn add_badge(r: &mut Row, word: &str) {
    match r.get_mut("badges").and_then(Value::as_array_mut) {
        Some(b) => b.push(json!(word)),
        None => {
            r.insert("badges".into(), json!([word]));
        }
    }
}

// ---------------------------------------------------------------- a described setting as rows

fn with(mut a: Value, b: Value) -> Value {
    if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
        a.extend(b);
    }
    a
}

/// The control for one value of a described setting.
fn control(kind: &str, f: &Value, value: Option<&Value>) -> Value {
    match kind {
        "toggle" => switch("", value.and_then(Value::as_bool).unwrap_or(false)),
        "choice" => {
            let mut options: Vec<Value> =
                f["choices"].as_array().into_iter().flatten().map(|c| json!({"value": c["value"], "label": c["label"]})).collect();
            let now = value.and_then(Value::as_str).unwrap_or("");
            if !options.iter().any(|o| o["value"] == now) {
                options.insert(0, json!({"value": now, "label": if now.is_empty() { "Automatic" } else { now }}));
            }
            json!({"type": "select", "value": now, "options": options})
        }
        "number" => {
            let (min, max) = (f["min"].as_f64().unwrap_or(0.0), f["max"].as_f64().unwrap_or(0.0));
            let step = f["step"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
            let now = value.cloned().unwrap_or(json!(0));
            if max > min && (max - min) / step <= 100.0 {
                json!({"type": "slider", "value": now, "min": min, "max": max, "step": step})
            } else {
                json!({"type": "field", "input": "number", "value": now, "maxLength": 20})
            }
        }
        _ => json!({"type": "field", "value": value.and_then(Value::as_str).unwrap_or(""), "placeholder": "Not set", "maxLength": 1000}),
    }
}

/// The rows of one setting described by its schema: one row, or one for each key of a map. `own` is what is set at the
/// level shown (`None` where there is only one level): a value set there can be taken back.
fn field_rows(f: &Value, now: Option<&Value>, own: Option<&Value>, change: &dyn Fn(Value) -> Value) -> Vec<Row> {
    let word = |k: &str| f[k].as_str().unwrap_or("");
    let row = |id: String, title: String, sub: &str, control: Value, set: bool, which: Value| {
        let mut it = item(id, "view", title).sub(sub).control(control).action(change(which.clone()));
        if set {
            it = it.badge("Changed here").actions(vec![button("back", "Use the usual", "x", change(with(which, json!({"clear": true}))))]);
        }
        it.done()
    };
    let key = word("key");
    if word("kind") != "map" {
        let value = now.filter(|v| !v.is_null()).or_else(|| f.get("default"));
        let set = own.is_some_and(|o| !o.is_null());
        return vec![row(format!("set-{key}"), word("label").into(), word("help"), control(word("kind"), f, value), set, json!({}))];
    }
    let kind = if word("mapOf").is_empty() { "text" } else { word("mapOf") };
    f["mapKeys"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(n, k)| {
            let sub = k["value"].as_str().unwrap_or("");
            let value = now.and_then(|m| m.get(sub)).or_else(|| f["default"].get(sub));
            let set = own.and_then(|o| o.get(sub)).is_some_and(|v| !v.is_null());
            let title = format!("{}: {}", word("label"), k["label"].as_str().unwrap_or(sub));
            row(
                format!("set-{key}-{sub}"),
                title,
                if n == 0 { word("help") } else { "" },
                control(kind, f, value),
                set,
                json!({"sub": sub}),
            )
        })
        .collect()
}

/// A row that opens an emulator's settings for the person, or for one of their games.
pub fn options_row(id: &str, name: &str, game: i64) -> Row {
    let of = if game > 0 { format!("&of={game}") } else { String::new() };
    item(format!("emulator-{id}"), "view", format!("Settings of {name}"))
        .icon("settings")
        .sub(if game > 0 { "For this game alone, and just for you." } else { "For every game you play with it, and just for you." })
        .route(format!("{OPTIONS}?item={id}{of}&name={}", query_escape(name)))
        .done()
}
