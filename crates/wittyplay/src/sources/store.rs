// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The sources behind WittyPlay's screens for the Apple TV and Android TV apps (and the phone apps),
//! which have no web view: the library, the store of cores and emulators, setup, refresh, console
//! photos and the performance profile (Go's sdui_store.go).
//!
//! Every action is one of WittyPlay's own commands (`screens.json` "commands"), which run its own
//! routes, and those check again that the person is an administrator. What needs a password or a
//! file (custom cores) stays on a computer, and a row says so.

use super::Row;
use super::online::{console_short, era_label, era_line, game_actions, game_item};
use super::{Ctx, cmd, cmd_confirm, cmd_with, item, nav, plural, switch, thousands};
use crate::api::cores::CoreChoice;
use crate::api::library::details::{game_refresh_words, library_refresh_state, refresh_words};
use crate::api::library::photos::photos_on;
use crate::consoles::ConsoleView;
use crate::gameitem::{item_console, item_number};
use crate::meta_sources::wikidata_on;
use crate::play::docker::catalog::CatalogEntry;
use crate::web::Fail;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use witty::host::ListItemsParams;
use witty::module::SourceAnswer;

const STORE_CONSOLE_PAGE: &str = "/page/wittyplay-store-console";

/// The rows of the store sources, setup, refresh, photos and performance.
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    Ok(match name {
        "wittyplay.storeConsoles" => {
            let console = c.ask.str("console");
            if console.is_empty() { store_consoles(c).await } else { store_console_rows(c, &console).await }
        }
        "wittyplay.setup" => setup_rows(c),
        "wittyplay.refresh" => refresh_rows(c).await?,
        "wittyplay.consolePhotos" => console_photo_rows(c).await,
        "wittyplay.performance" => performance_rows(c).await,
        "wittyplay.storeEmulators" => match c.app.play.docker(c.app)?.catalog() {
            Ok(entries) => emulator_rows(c, &entries),
            Err(e) => return Err(Fail::new(500, "PLAY500", e)),
        },
        _ => vec![],
    })
}

// ---------------------------------------------------------------- the library

/// `wittyplay.library`: a games library's games of one console, for its shelf; with no console, the
/// consoles it (or every games library) has games for, as tiles that open the library.
pub async fn library(c: &Ctx<'_>) -> Result<SourceAnswer, Fail> {
    let lib = c.ask.str("library");
    let console = c.ask.str("console");
    let every = c.ask.str("every") == "true";
    if !console.is_empty() {
        return library_games(c, &lib, Some(&console), &BTreeMap::new()).await;
    }
    if every {
        let filter = filter_of(c);
        return library_games(c, &lib, None, &filter).await;
    }
    let all = library_consoles(c, &lib).await?;
    Ok(super::page(all, c.ask.offset, c.ask.limit))
}

/// What the page's FilterBar says: a genre, a score at least, and how to sort.
fn filter_of(c: &Ctx<'_>) -> BTreeMap<String, String> {
    match c.ask.params.get("filter") {
        Some(Value::Object(m)) => {
            m.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect()
        }
        _ => BTreeMap::new(),
    }
}

/// How a page's FilterBar narrows and sorts a library: a genre, a score at least, and title, added
/// (newest first), rating (best first) or released (latest first; desc=0 earliest first).
#[derive(Debug, PartialEq)]
pub struct Filtered {
    /// The genre ("" for any), at most 100 bytes.
    pub genre: String,
    /// A score at least (0: any).
    pub min_rating: f64,
    /// `title`, `added`, `rating` or `released`.
    pub sort: &'static str,
    /// Greatest or last first.
    pub desc: bool,
}

impl Filtered {
    /// Reads what the page sent.
    pub fn of(filter: &BTreeMap<String, String>) -> Filtered {
        let get = |k: &str| filter.get(k).map(String::as_str).unwrap_or("");
        let mut genre = get("genre").to_string();
        while genre.len() > 100 {
            genre.pop();
        }
        let min_rating = get("minRating").parse::<f64>().ok().filter(|v| *v > 0.0 && *v <= 10.0).unwrap_or(0.0);
        let (sort, desc) = match get("sort") {
            "added" => ("added", get("desc") != "0"),
            "rating" => ("rating", get("desc") != "0"),
            "released" => ("released", get("desc") != "0"),
            _ => ("title", get("desc") == "1"),
        };
        Filtered { genre, min_rating, sort, desc }
    }
}

/// Games of a library in this person's view; every games library when none is named.
async fn all_games(c: &Ctx<'_>, library: &str) -> Result<Vec<witty::host::Item>, Fail> {
    let host = c.host;
    let libs: Vec<String> = if library.is_empty() {
        host.list_libraries().await?.libraries.into_iter().filter(|l| l.kind == "games").map(|l| l.id).collect()
    } else {
        vec![library.to_string()]
    };
    let mut out = vec![];
    for lib in libs {
        let mut cursor = None;
        loop {
            let q = ListItemsParams {
                library: Some(lib.clone()),
                kind: Some("game".into()),
                limit: Some(500),
                cursor: cursor.clone(),
                detail: Some(true),
                ..Default::default()
            };
            // a library this person can't open is left out
            let Ok(p) = host.list_items(&q).await else { break };
            out.extend(p.items);
            cursor = p.next;
            if cursor.is_none() || out.len() >= 20000 {
                break;
            }
        }
    }
    Ok(out)
}

/// One page of a console's games (or all, filtered), by the page's sort: in one library, or in every
/// games library the person may open.
async fn library_games(c: &Ctx<'_>, library: &str, console: Option<&str>, filter: &BTreeMap<String, String>) -> Result<SourceAnswer, Fail> {
    if let Some(k) = console
        && wittyplay_core::consoles::by_id(k).is_none()
    {
        return Ok(SourceAnswer::default());
    }
    let limit = if c.ask.limit == 0 || c.ask.limit > 500 { 500 } else { c.ask.limit };
    let mut games = all_games(c, library).await?;
    if let Some(k) = console {
        games.retain(|g| item_console(g) == k);
    }
    let score = |g: &witty::host::Item| g.detail.as_ref().and_then(|d| d.score).unwrap_or(0.0);
    let f = Filtered::of(filter);
    if !f.genre.is_empty() {
        games.retain(|g| g.detail.as_ref().is_some_and(|d| d.genres.iter().any(|x| x.eq_ignore_ascii_case(&f.genre))));
    }
    if f.min_rating > 0.0 {
        games.retain(|g| score(g) >= f.min_rating);
    }
    match f.sort {
        "added" => games.sort_by_key(|g| g.added.map_or(0, |t| t.as_second())),
        "rating" => games.sort_by(|a, b| score(a).total_cmp(&score(b))),
        "released" => games.sort_by_key(|g| g.year.unwrap_or(i64::MIN)),
        _ => games.sort_by_key(|g| g.title.to_lowercase()),
    }
    // the sorts above run least first; newest and best rated come first unless the page says otherwise
    if f.desc {
        games.reverse();
    }
    let total = games.len();
    let rest: Vec<_> = games.into_iter().skip(c.ask.offset).collect();
    let more = rest.len() > limit;
    let out = rest
        .iter()
        .take(limit)
        .map(|g| {
            let (mut it, line) = era_line(game_item(c, g), &item_console(g));
            if !line.is_empty() && !it.0.contains_key("subtitle") {
                it = it.sub(line.join(" · "));
            }
            it.actions(game_actions(item_number(g), false)).done()
        })
        .collect();
    Ok(SourceAnswer { items: out, next: more.then(|| (c.ask.offset + limit).to_string()), total: Some(total as i64), ..Default::default() })
}

/// The consoles a library (every games library, with none) has games for, as tiles in the order of
/// the console list, each with how many and opening the library that holds them: the one kept for
/// that console, else the one with the most of its games.
async fn library_consoles(c: &Ctx<'_>, library: &str) -> Result<Vec<Row>, Fail> {
    let (mut total, mut home) = console_homes(c, library).await?;
    // A console a scan has sorted games into shows before they are listed.
    let mut early = std::collections::BTreeSet::new();
    for (l, scan) in super::scans_seen(c, library).await? {
        for (k, n) in scan.consoles {
            if early.contains(&k) || !total.contains_key(&k) {
                *total.entry(k.clone()).or_default() += n as i64;
                home.entry(k.clone()).or_insert_with(|| l.id.clone());
                early.insert(k);
            }
        }
    }
    let mut out = vec![];
    for k in wittyplay_core::consoles::all().iter() {
        let n = total.get(&k.id).copied().unwrap_or(0);
        if k.hidden || n == 0 {
            continue;
        }
        let mut it = item(&k.id, "view", console_short(c, &k.id))
            .sub(format!("{n} {}{}", plural(n, "game", "games"), if early.contains(&k.id) { " so far" } else { "" }))
            .count(n)
            .icon("game")
            .route(format!("/library/{}?tab=consoles", home.get(&k.id).cloned().unwrap_or_default()));
        if let Some((badge, _)) = era_label(crate::consoles::era_and_ports(&k.id).0) {
            it = it.badges([badge]);
        }
        out.push(it.done());
    }
    Ok(out)
}

/// Counts each console's games across the games libraries this person can open (or the one named),
/// and picks the library a console opens: the one kept for that console, else the one with the most
/// of its games.
pub async fn console_homes(c: &Ctx<'_>, library: &str) -> Result<(BTreeMap<String, i64>, BTreeMap<String, String>), Fail> {
    let host = c.host;
    let libs = host.list_libraries().await?.libraries;
    let (mut total, mut home, mut best) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::<String, i64>::new());
    for l in libs.iter().filter(|l| l.kind == "games" && (library.is_empty() || l.id == library)) {
        let games = all_games(c, &l.id).await?;
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        for g in &games {
            let k = item_console(g);
            if !k.is_empty() {
                *counts.entry(k).or_default() += 1;
            }
        }
        for (k, n) in counts {
            *total.entry(k.clone()).or_default() += n;
            // The host's library has no console it is kept for, so the one with the most of its games.
            if n > best.get(&k).copied().unwrap_or(0) {
                home.insert(k.clone(), l.id.clone());
                best.insert(k, n);
            }
        }
    }
    Ok((total, home))
}

// ---------------------------------------------------------------- the store: consoles

fn non_empty<'a>(s: &[&'a str]) -> &'a str {
    s.iter().find(|x| !x.trim().is_empty()).copied().unwrap_or("")
}

/// Whether a console plays here, in a word or two for a row's end, and in a line.
pub fn standing(v: &ConsoleView) -> (String, String) {
    if v.ready {
        let mut line = "Plays here".to_string();
        let now = plays_on(v);
        if !now.is_empty() {
            line = format!("Plays with {now}");
        }
        if v.software {
            line += ", drawn by the processor";
        }
        return ("Plays here".into(), line);
    }
    if v.reason == "gpu" {
        return (
            "Needs a graphics card".into(),
            non_empty(&[&v.message, "Its games are drawn with a graphics card, and this server has none it can use."]).into(),
        );
    }
    if v.reason == "unavailable" {
        return ("Not on this server".into(), non_empty(&[&v.message, &v.console.unavailable]).into());
    }
    if !v.blocked.is_empty() || !v.bios_missing.is_empty() {
        return ("Needs a BIOS".into(), format!("Needs your own BIOS file, such as {}.", non_empty(&[&v.blocked, &v.bios_missing])));
    }
    if v.reason == "emulator" {
        return ("Needs an emulator".into(), non_empty(&[&v.message, "Install its standalone emulator."]).into());
    }
    ("Needs a core".into(), non_empty(&[&v.message, "Install a core, the free program that plays its games."]).into())
}

/// The core a console's games play on now: its default, else the first installed.
pub fn plays_on(v: &ConsoleView) -> String {
    if let Some(c) = v.installed.iter().find(|c| c.id == v.default_core) {
        return c.name.clone();
    }
    if let Some(c) = v.installed.first() {
        return c.name.clone();
    }
    v.emulators.iter().find(|e| e.id == v.standalone).map(|e| e.name.clone()).unwrap_or_default()
}

/// How far a download has got, as a row's end says it: "42%", or "Downloading" with no size.
pub fn percent(got: i64, total: i64) -> String {
    if total > 0 { format!("{}%", (got * 100 / total).min(99)) } else { "Downloading".into() }
}

/// How far a console's core downloads have got, when one is under way.
fn installing(c: &Ctx<'_>, v: &ConsoleView) -> String {
    v.console
        .cores
        .iter()
        .map(|k| &k.id)
        .find_map(|id| install_progress(c.app, id))
        .map(|(got, total)| percent(got, total))
        .unwrap_or_default()
}

/// A row for each console, those with games first (most first), each opening the console's own rows.
/// Its end says whether it plays here, or how far a core's download has got.
async fn store_consoles(c: &Ctx<'_>) -> Vec<Row> {
    let mut views = crate::api::cores::gaming_consoles(c.app, c.host).await;
    views.sort_by_key(|v| std::cmp::Reverse(v.total_games));
    let mut out = vec![];
    for v in &views {
        let (mut word, mut line) = standing(v);
        if v.total_games > 0 {
            line = format!("{} {} · {line}", v.total_games, plural(v.total_games, "game", "games"));
        }
        let p = installing(c, v);
        if !p.is_empty() {
            word = format!("Installing {p}");
        }
        let to = format!(
            "{STORE_CONSOLE_PAGE}?item={}&name={}",
            super::online::query_escape(&v.console.id),
            super::online::query_escape(&v.console.name)
        );
        out.push(
            item(format!("console-{}", v.console.id), "view", &v.console.name).sub(line).trailing(word).icon("game").action(nav(to)).done(),
        );
    }
    out.push(on_a_computer(
        "custom",
        "Custom cores and consoles",
        "Adding a core of your own needs your password and a file upload: open WittyPlay's Settings, Cores & emulators, in a browser.",
    ));
    out
}

/// A row for something done only in a browser: it says where, and does nothing.
fn on_a_computer(id: &str, what: &str, how: &str) -> Row {
    item(format!("computer-{id}"), "view", format!("On a computer: {what}")).sub(how).icon("info").done()
}

/// One console's rows: the core it plays on, as a choice of those installed; each of its cores, with
/// a row to install it, download it again or remove it; any custom cores; and its BIOS files.
async fn store_console_rows(c: &Ctx<'_>, id: &str) -> Vec<Row> {
    let views = crate::api::cores::gaming_consoles(c.app, c.host).await;
    let Some(v) = views.iter().find(|v| v.console.id == id) else { return vec![] };
    let Some(console) = wittyplay_core::consoles::by_id(&v.console.id) else { return vec![] };
    let ch = crate::api::cores::core_choices(c.app, c.host, &console, 0).await;
    let (mut word, line) = standing(v);
    let p = installing(c, v);
    if !p.is_empty() {
        word = format!("Installing {p}");
    }
    let mut out = vec![item("standing", "view", &v.console.name).sub(line).trailing(word).icon("game").done()];

    // The core its games play on: Automatic, or one of those installed.
    let mut auto = "Automatically".to_string();
    if let Some(k) = ch.choices.iter().find(|k| k.id == ch.effective) {
        auto = format!("Automatically ({} now)", k.name);
    }
    let mut options = vec![json!({"value": "", "label": auto})];
    options.extend(ch.choices.iter().filter(|k| k.installed).map(|k| json!({"value": k.id, "label": k.name})));
    let mut choose = json!({"type": "select", "name": "core", "value": ch.choice, "options": options});
    if choose["options"].as_array().is_some_and(|o| o.len() == 1) {
        choose["disabled"] = json!(true);
        choose["why"] = json!("Install one of its cores first.");
    }
    out.push(
        item("plays-with", "view", "Plays with")
            .sub("The core its games start on, unless a game has its own.")
            .icon("settings")
            .control(choose)
            .action(cmd("wittyplay:console.core", &v.console.id))
            .done(),
    );
    for k in &ch.choices {
        if k.source == "custom" && !v.console.cores.iter().any(|l| l.id == k.id) {
            out.push(
                item(format!("core-{}", k.id), "view", &k.name)
                    .sub(format!("A custom core: third-party, unverified. Licence: {}.", non_empty(&[&k.license, "not known"])))
                    .trailing("Ready")
                    .icon("plug")
                    .badges(["Custom"])
                    .done(),
            );
            continue;
        }
        out.extend(core_rows(c, k, ch.can_download));
    }
    for b in &v.console.bios {
        let found = v.bios_found.contains(&b.file);
        let mut it = item(format!("bios-{}", b.file), "view", format!("BIOS: {}", b.file))
            .icon("check")
            .trailing("Found")
            .sub(format!("Found. {}", b.for_));
        if !found {
            it = it.icon("info").sub(format!("Not found yet. {}", b.for_)).trailing("Optional");
            if b.required {
                it = it.icon("warning").trailing("Needed");
            }
        }
        out.push(it.done());
    }
    if !v.console.bios.is_empty() {
        out.push(
            item("bios-how", "view", "Adding BIOS files")
                .icon("folder")
                .sub(format!(
                    "Put yours in a folder named {} beside your {} games. Each is found by its checksum after a scan, or when you press Play. They're never downloaded for you.",
                    wittyplay_core::bios::BIOS_FOLDER_NAME,
                    v.console.short
                ))
                .done(),
        );
    }
    out.push(on_a_computer(
        &format!("custom-{}", v.console.id),
        &format!("a core of your own for {}", v.console.short),
        "Adding or changing a custom core needs your password and a file upload: WittyPlay's Settings, Cores & emulators, in a browser.",
    ));
    out
}

/// One core of a console's: what it is and whether it's here, then what can be done with it: install
/// it (the row says its licence is accepted), or download it again and remove it. A download under way
/// says how far it has got instead.
fn core_rows(c: &Ctx<'_>, k: &CoreChoice, can_download: bool) -> Vec<Row> {
    let mut sub = vec![];
    if !k.about.is_empty() {
        sub.push(k.about.clone());
    }
    sub.push(format!("Licence: {}.", non_empty(&[&k.license, "not known"])));
    if let Some(f) = bios_missing(k) {
        sub.push(format!("Needs your own BIOS file, such as {f}."));
    }
    let mut info = item(format!("core-{}", k.id), "view", &k.name).icon("game");
    if k.recommended {
        info = info.badges(["Recommended"]);
    }
    if let Some((got, total)) = install_progress(c.app, &k.id) {
        let line = sub.join(" ");
        return vec![info.sub(line).trailing(format!("Installing {}", percent(got, total))).done()];
    }
    let mut extra = String::new();
    let trailing = if k.installed && k.source == "installed" {
        "Installed"
    } else if k.installed && k.source == "retroarch" {
        "In RetroArch's folder"
    } else if k.installed {
        "Found on this server"
    } else if not_for_here(k) {
        "Not for this server"
    } else if needs_gpu(k) {
        "Needs a graphics card"
    } else if !can_download {
        extra = " There are no prebuilt cores for this platform: install it with your system's packages, or place it in the cores folder."
            .into();
        "No downloads here"
    } else {
        "Not installed"
    };
    let mut out = vec![info.sub(format!("{}{extra}", sub.join(" "))).trailing(trailing).done()];
    let install = cmd("wittyplay:core.install", &k.id);
    if k.can_install {
        out.push(
            item(format!("install-{}", k.id), "view", format!("Accept {} and install {}", non_empty(&[&k.license, "its licence"]), k.name))
                .icon("download")
                .sub("Downloads it from buildbot.libretro.com, the libretro project's build server. It stays its authors' work, a separate program.")
                .action(install)
                .done(),
        );
    } else if k.installed && k.source == "installed" {
        out.push(
            item(format!("update-{}", k.id), "view", format!("Update {}", k.name))
                .icon("download")
                .sub(format!("Downloads the newest build again, under the same licence ({}).", non_empty(&[&k.license, "its own"])))
                .action(install)
                .done(),
        );
        out.push(
            item(format!("remove-{}", k.id), "view", format!("Remove {}", k.name))
                .icon("warning")
                .sub("Saves stay: they belong to people and games, not cores. Install it again any time.")
                .action(cmd("wittyplay:core.remove", &k.id))
                .done(),
        );
    }
    out
}

/// A BIOS file a core needs and this server doesn't have, by name.
fn bios_missing(k: &CoreChoice) -> Option<&String> {
    k.bios.as_ref().filter(|b| !b.found).and_then(|b| b.files.first())
}

/// The server can't run it: there's no build of it for this machine.
fn not_for_here(k: &CoreChoice) -> bool {
    k.support.as_ref().is_some_and(|s| !s.here.build)
}

/// It needs a graphics card this server lacks.
fn needs_gpu(k: &CoreChoice) -> bool {
    k.support.as_ref().is_some_and(|s| s.here.draws == crate::platforms::DRAWS_NONE)
}

/// How far a core's download or a standalone emulator's install has got (bytes got, bytes in all), when one is under way.
fn install_progress(app: &crate::app::App, id: &str) -> Option<(i64, i64)> {
    if let Ok(e) = app.engine()
        && let Some(p) = e.cores.install_progress(id)
    {
        return Some(p);
    }
    None
}

/// The profiles as rows for every app: the one in use checked, the one this hardware suggests marked, each choosing itself.
async fn performance_rows(c: &Ctx<'_>) -> Vec<Row> {
    let in_use = crate::api::performance::profile(c.app).id;
    let gpu = c.app.gpu_status(c.host).await;
    let missing = c.app.gpu_missing(c.host).await;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (rec, why) = crate::api::performance::recommend_profile(threads, &gpu, &missing);
    let list = crate::api::performance::profiles();
    let mut out = vec![];
    for p in &list {
        let (trailing, icon) = match (p.id == in_use, p.id == rec) {
            (true, true) => ("In use, suggested", "check"),
            (true, false) => ("In use", "check"),
            (false, true) => ("Suggested", "chart"),
            (false, false) => ("", "chart"),
        };
        let mut it = item(format!("profile-{}", p.id), "view", p.label).icon(icon).sub(format!("{}: {}. {}", p.for_, p.examples, p.does));
        if !trailing.is_empty() {
            it = it.trailing(trailing);
        }
        out.push(it.action(cmd("wittyplay:performance.set", p.id)).done());
    }
    let label = list.iter().find(|p| p.id == rec).map_or("", |p| p.label);
    out.push(item("profile-why", "view", format!("Why {label} is suggested")).icon("info").sub(why).done());
    out
}

// ---------------------------------------------------------------- the store: standalone emulators

/// How big a download is, to start a row's line, when known.
pub fn size_words(n: i64) -> String {
    if n <= 0 { String::new() } else { format!("A {} MB download. ", (n >> 20).max(1)) }
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A row for each standalone emulator (its consoles, licence, firmware and whether it is here), then
/// what can be done with it: accept its licence and install it, update it, stop a download, remove
/// it. One that's never downloaded says it is installed on a computer.
pub fn emulator_rows(c: &Ctx<'_>, entries: &[CatalogEntry]) -> Vec<Row> {
    let mut out = vec![];
    for e in entries {
        let systems: Vec<String> = e.systems.iter().map(|s| console_short(c, s)).collect();
        let mut sub = vec![];
        if !systems.is_empty() {
            sub.push(format!("Plays {}.", systems.join(", ")));
        }
        sub.push(format!("Licence: {}.", non_empty(&[&e.license, "not known"])));
        if !e.bios.is_empty() {
            sub.push(format!("Firmware: {} of {} found.", e.bios.iter().filter(|b| b.present).count(), e.bios.len()));
        }
        let mut info = item(format!("emulator-{}", e.id), "view", &e.name).icon("game");
        if e.experimental {
            info = info.badges(["Experimental"]);
        }
        let running = e.job.as_ref().is_some_and(|j| j.state == "running");
        let trailing = if let Some(j) = e.job.as_ref().filter(|j| j.state == "running") {
            if !j.phase.is_empty() && j.phase != "downloading" { "Installing".to_string() } else { percent(j.got, j.total) }
        } else if let Some(j) = e.job.as_ref().filter(|j| j.state == "failed") {
            sub.push(j.error.clone());
            "Didn't install".into()
        } else if e.installed.is_some() && e.update_available {
            format!("Update to {}", e.version)
        } else if let Some(v) = &e.installed {
            non_empty(&[&format!("Installed {}", v.version), "Installed"]).to_string()
        } else if !e.installable {
            if e.manual.is_none() && !e.why.is_empty() {
                sub.push(format!("{}.", upper_first(&e.why)));
            }
            "Can't install here".into()
        } else {
            "Not installed".into()
        };
        if e.installed.is_some() && !e.why_not.is_empty() {
            sub.push(e.why_not.clone());
        }
        out.push(info.sub(sub.join(" ")).trailing(trailing).done());

        let install = cmd_with("wittyplay:emulator.install", &e.id, json!({"license": e.license}));
        if running {
            out.push(
                item(format!("cancel-{}", e.id), "view", format!("Stop installing {}", e.name))
                    .icon("warning")
                    .action(cmd("wittyplay:emulator.cancel", &e.id))
                    .done(),
            );
            continue;
        }
        if let (Some(m), None) = (&e.manual, &e.installed) {
            let m = &m.download;
            out.push(on_a_computer(
                &format!("emulator-{}", e.id),
                &format!("installing {}", e.name),
                &format!(
                    "{} is never downloaded: install it from {m}, then add it in WittyPlay's Settings, Standalone emulators, in a browser.",
                    e.name
                ),
            ));
        } else if e.installable && e.installed.is_none() {
            out.push(
                item(
                    format!("install-{}", e.id),
                    "view",
                    format!("Accept {} and install {}", non_empty(&[&e.license, "its licence"]), e.name),
                )
                .icon("download")
                .sub(format!(
                    "{}It is its authors' work, under its own licence, and runs as a separate program.",
                    size_words(e.download_bytes)
                ))
                .action(install)
                .done(),
            );
        } else if e.installable && e.update_available {
            out.push(
                item(
                    format!("update-{}", e.id),
                    "view",
                    format!("Accept {} and update to {}", non_empty(&[&e.license, "its licence"]), e.version),
                )
                .icon("download")
                .sub(format!("{}Its settings and saves stay.", size_words(e.download_bytes)))
                .action(install)
                .done(),
            );
        }
        if e.installed.is_some() {
            out.push(
                item(format!("remove-{}", e.id), "view", format!("Remove {}", e.name))
                    .icon("warning")
                    .sub("Saves stay. Install it again any time.")
                    .action(cmd("wittyplay:emulator.remove", &e.id))
                    .done(),
            );
        }
    }
    out.push(on_a_computer(
        "emulators",
        "container images, your own emulator programs and each emulator's settings",
        "These are set in WittyPlay's Settings, Standalone emulators, in a browser.",
    ));
    out
}

// ---------------------------------------------------------------- setup

/// The first-run step: Done or Do this later; once finished, a card saying so.
fn setup_rows(c: &Ctx<'_>) -> Vec<Row> {
    if c.app.config::<bool>("setupDone").ok().flatten() == Some(true) {
        return vec![
            item("finished", "view", "WittyPlay is set up")
                .icon("check")
                .sub("It's no longer on Home. Everything here is also in WittyPlay's Settings.")
                .action(json!({"type": "back"}))
                .done(),
        ];
    }
    vec![
        item("done", "view", "Done")
            .icon("check")
            .sub("Stop showing \"Finish setting up WittyPlay\" on Home.")
            .action(json!({"type": "command", "op": "wittyplay:setup.done"}))
            .done(),
        item("later", "view", "Do this later")
            .icon("history")
            .sub("Everything here is also in WittyPlay's Settings.")
            .action(json!({"type": "command", "op": "wittyplay:setup.later"}))
            .done(),
    ]
}

// ---------------------------------------------------------------- refresh game details

/// Refresh game details for a games library or, without one, for one game: the row that starts it, its
/// end saying how far it has got. Nothing for what isn't a games library or a game WittyPlay knows.
async fn refresh_rows(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let library = c.ask.int("library");
    if library <= 0 {
        let id = c.ask.int("item");
        if id <= 0 {
            return Ok(vec![]);
        }
        let Some(words) = game_refresh_words(c.app, id)? else { return Ok(vec![]) };
        return Ok(vec![
            item("refresh", "view", "Refresh game details")
                .icon("history")
                .trailing(words)
                .sub("Its titles, art, logos and details, fetched again. Edits stay.")
                .action(cmd("wittyplay:game.refresh", id.to_string()))
                .done(),
        ]);
    }
    let st = library_refresh_state(c.app, library)?;
    let games = st["games"].as_i64().unwrap_or(0);
    if games == 0 {
        return Ok(vec![]);
    }
    Ok(vec![
        item("refresh", "view", "Refresh game details")
            .icon("history")
            .trailing(refresh_words(&st))
            .sub(format!("All {} games: titles, art, logos and details again. Edits stay.", thousands(games)))
            .action(cmd_confirm(
                "wittyplay:library.refresh",
                library.to_string(),
                "Look up every game in this library again? It runs in the background, and a big library takes a while.",
            ))
            .done(),
    ])
}

// ---------------------------------------------------------------- console photos

/// The opt-in to console photos from Wikimedia: one switch, and why it does nothing while Wikidata may
/// not be asked.
async fn console_photo_rows(c: &Ctx<'_>) -> Vec<Row> {
    let on = photos_on(c.app);
    let (op, trailing) = if on { ("wittyplay:consolePhotos.off", "On") } else { ("wittyplay:consolePhotos.on", "Off") };
    let mut action = json!({"type": "command", "op": op});
    if on {
        action["confirm"] = json!("Turn off console photos? Every one downloaded is deleted.");
    }
    let mut out = vec![
        item("console-photos", "view", "Download console photos from Wikimedia")
            .icon("photo")
            .trailing(trailing)
            .sub("Each console's hardware, credited with its author and licence.")
            .control(switch("", on))
            .action(action)
            .done(),
    ];
    if on && !wikidata_on(c.app) {
        out.push(
            item("wikidata-off", "view", "Wikidata is switched off")
                .icon("info")
                .sub("It's off in the game sources, so no photos are fetched.")
                .done(),
        );
    }
    out
}
