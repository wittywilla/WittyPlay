// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The sources behind WittyPlay's screens for the Apple TV and Android TV apps (and the phone apps),
//! which have no web view: the store of cores, setup, refresh, console photos, the performance profile
//! and what this server plays games with. Standalone emulators are in `emulators.rs`, custom cores in
//! `custom.rs`.
//!
//! Every action is one of WittyPlay's own commands (`screens.json` "commands"), which run its own
//! routes, and those check again that the person is an administrator.

use super::{Ctx, Row, cmd, cmd_confirm, item, nav, plural, switch, thousands};
use crate::api::cores::CoreChoice;
use crate::api::library::details::{game_refresh_words, library_refresh_state, refresh_words};
use crate::api::library::photos::photos_on;
use crate::consoles::ConsoleView;
use crate::meta_sources::wikidata_on;
use crate::web::Fail;
use serde_json::{Value, json};

const STORE_CONSOLE_PAGE: &str = "/page/wittyplay-store-console";

/// The rows of the store sources, setup, refresh, photos and performance.
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    Ok(match name {
        "wittyplay.storeConsoles" => {
            let console = c.ask.str("console");
            if console.is_empty() { store_consoles(c).await } else { store_console_rows(c, &console).await }
        }
        "wittyplay.setup" => setup_rows(c),
        "wittyplay.starter" => starter_rows(c),
        "wittyplay.refresh" => refresh_rows(c).await?,
        "wittyplay.consolePhotos" => console_photo_rows(c).await,
        "wittyplay.onlineLookups" => online_rows(c),
        "wittyplay.performance" => performance_rows(c).await,
        "wittyplay.serverFacts" => server_facts(c).await?,
        _ => vec![],
    })
}

/// The starter games that come with the package: one row that adds them, or takes them away again.
fn starter_rows(c: &Ctx<'_>) -> Vec<Row> {
    let Some(pack) = crate::api::starter::pack(c.app).filter(|_| c.who.admin) else { return vec![] };
    let names = pack.games.iter().map(|g| format!("{} ({})", g.title, g.license)).collect::<Vec<_>>().join(", ");
    let row = if crate::api::starter::added(c.app).is_some() {
        item("starter", "view", "Remove the starter games")
            .icon("game")
            .sub("Takes away their library and what was added with them. Your own games stay.")
            .action(cmd_confirm("wittyplay:starter.remove", String::new(), "Remove the starter games? Your own games stay."))
    } else {
        item("starter", "view", "Add starter games")
            .icon("game")
            .sub(format!("Something to play right away, in a library of its own: {names}. Free to share, credited in this package."))
            .action(cmd("wittyplay:starter.add", ""))
    };
    vec![row.done()]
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
    ("Needs a download".into(), non_empty(&[&v.message, "One small free program plays its games. Set it up once."]).into())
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
    out.push(custom_row("Cores of your own, and consoles WittyPlay doesn't know."));
    out
}

/// The way to custom cores and consoles.
fn custom_row(words: &str) -> Row {
    item("custom", "view", "Custom cores and consoles").sub(words).icon("plug").action(nav("/page/wittyplay-custom")).done()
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
                    .sub(format!("A custom core: third-party, unverified. License: {}.", non_empty(&[&k.license, "not known"])))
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
                    "Add yours below, or put them in a folder named {} beside your {} games. Each is known by its checksum. They're never downloaded for you.",
                    wittyplay_core::bios::BIOS_FOLDER_NAME,
                    v.console.short
                ))
                .done(),
        );
    }
    out.push(custom_row(&format!("Play {} games on a core of your own.", v.console.short)));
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
    sub.push(format!("License: {}.", non_empty(&[&k.license, "not known"])));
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
    } else if k.installed {
        "Found on this server"
    } else if not_for_here(k) {
        "Not for this server"
    } else if needs_gpu(k) {
        "Needs a graphics card"
    } else if !can_download {
        extra = " There are no prebuilt cores for this platform.".into();
        "No downloads here"
    } else if k.files_unavailable {
        extra = " The support files it needs can't be installed yet in this version of WittyPlay, so its games don't start.".into();
        "Can't be installed yet"
    } else {
        "Not installed"
    };
    let mut out = vec![info.sub(format!("{}{extra}", sub.join(" "))).trailing(trailing).done()];
    let install = core_install(&k.id);
    if k.can_install {
        out.push(
            item(format!("install-{}", k.id), "view", format!("Download {}", k.name))
                .icon("download")
                .sub("Optional. You read who makes it and its license first.")
                .action(install)
                .done(),
        );
    } else if k.installed && k.source == "installed" {
        out.push(
            item(format!("update-{}", k.id), "view", format!("Update {}", k.name))
                .icon("download")
                .sub(format!("Downloads the newest build again, under the same license ({}).", non_empty(&[&k.license, "its own"])))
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

/// Downloads a core, after what it is and its licence have been read.
pub(super) fn core_install(id: &str) -> Value {
    let mut a = cmd("wittyplay:core.install", id);
    if let Some(t) = wittyplay_core::terms::core_terms(id) {
        a["confirm"] = json!(format!("{} Download it?", t.text));
    }
    a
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

// ---------------------------------------------------------------- what this server plays with

/// What games are played with here: the runner, the card, the encoders games may use, the folders, the room unpacked
/// games take, and what the runner puts right for some cores.
async fn server_facts(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let who = c.asker();
    let (_, v) = crate::api::cores::do_gaming(c.app, c.host, &who).await?;
    let (_, fixes) = crate::api::gaming::do_core_fixes(c.app, c.host, &who).await?;
    let fact = |id: &str, title: &str, sub: &str, icon: &str| item(id, "view", title).icon(icon).sub(sub);
    let runner = v["runner"].as_str().unwrap_or("");
    let mut out = vec![if runner.is_empty() {
        fact(
            "runner",
            "Game runner",
            "It is missing from this install, and games can't start without it. Install WittyPlay again.",
            "warning",
        )
        .done()
    } else {
        fact("runner", "Game runner", runner, "check").done()
    }];
    let gpu = &v["gpu"];
    out.push(match (gpu["name"].as_str().unwrap_or(""), gpu["error"].as_str().unwrap_or("")) {
        ("", "") => fact("gpu", "Graphics card", "It is being checked.", "history").done(),
        ("", why) => fact("gpu", "Graphics card", &format!("None this server can use: {why}"), "warning").done(),
        (name, _) => fact("gpu", "Graphics card", name, "check").done(),
    });
    match v["encoders"].as_array() {
        None => out.push(fact("encoders", "Hardware encoders", "The server couldn't say which it has.", "warning").done()),
        Some(list) if list.is_empty() => {
            out.push(
                fact("encoders", "Hardware encoders", "None works here, so the processor makes the picture for the stream.", "info").done(),
            );
        }
        Some(list) => out.extend(list.iter().map(|e| {
            let (name, label) = (e["name"].as_str().unwrap_or(""), e["label"].as_str().unwrap_or(""));
            fact(
                &format!("encoder-{name}"),
                &format!("Encode with {label}"),
                "It makes a game's picture for the stream, and leaves the processor to the game.",
                "chart",
            )
            .control(switch("", e["on"] == json!(true)))
            .action(cmd("wittyplay:encoder.set", name))
            .done()
        })),
    }
    out.push(fact("running", "Games being played", "", "play").trailing(v["running"].as_i64().unwrap_or(0).to_string()).done());
    let used = v["unpackedBytes"].as_i64().unwrap_or(0);
    let unpacked = fact(
        "unpacked",
        "Games kept ready",
        "A game is copied here when played, and unpacked if it needs it, for the next time.",
        "folder",
    );
    out.push(if used > 0 {
        unpacked
            .trailing(format!("{:.1} GB", used as f64 / 1_073_741_824.0))
            .action(cmd_confirm("wittyplay:unpacked.empty", "", "Empty it? The games in it are got ready again when they are next played."))
            .done()
    } else {
        unpacked.trailing("Empty").done()
    });
    out.push(fact("cores-folder", "Cores folder", v["coresDir"].as_str().unwrap_or(""), "folder").done());
    out.push(fact("bios-folder", "BIOS folder", v["systemDir"].as_str().unwrap_or(""), "folder").done());
    if fixes["on"] == json!(true) {
        out.extend(fixes["fixes"].as_array().into_iter().flatten().map(|f| {
            fact(
                &format!("fix-{}", f["id"].as_str().unwrap_or("")),
                &format!("Put right as it runs: {}", f["title"].as_str().unwrap_or("")),
                f["about"].as_str().unwrap_or(""),
                "check",
            )
            .done()
        }));
    }
    Ok(out)
}

// ---------------------------------------------------------------- setup

/// The first-run step: Done or Do this later. Both are the server's own commands, which take the step
/// off Home. Done waits for the choice whether games are looked up online.
fn setup_rows(c: &Ctx<'_>) -> Vec<Row> {
    let end = |op: &str| json!({"type": "command", "op": op, "params": {"module": "wittyplay", "step": "games"}});
    let done = item("done", "view", "Done").icon("check");
    let done = if c.app.db().is_ok_and(|db| crate::online::is_chosen(&db)) {
        done.sub("Stop showing \"Finish setting up WittyPlay\" on Home.").action(end("setup.done"))
    } else {
        done.sub("First choose, further up, whether your games are looked up online.")
    };
    vec![
        done.done(),
        item("later", "view", "Do this later")
            .icon("history")
            .sub("Everything here is also in WittyPlay's Settings.")
            .action(end("setup.skip"))
            .done(),
    ]
}

// ---------------------------------------------------------------- refresh game details

/// Refresh game details for a games library or, without one, for one game: the row that starts it, its
/// end saying how far it has got. Nothing for what isn't a games library or a game WittyPlay knows.
async fn refresh_rows(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let library = c.ask.int("library");
    // Off: nothing is looked up, so there is no progress to tell of.
    let off = !crate::online::online_on(&*c.app.db()?);
    let off_row =
        || item("refresh", "view", "Online lookups").icon("history").trailing("Off").sub("Nothing sent. Turn on in Settings.").done();
    if library <= 0 {
        let id = c.ask.int("item");
        if id <= 0 {
            return Ok(vec![]);
        }
        let Some(words) = game_refresh_words(c.app, id)? else { return Ok(vec![]) };
        if off {
            return Ok(vec![off_row()]);
        }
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
    let check = item("review", "view", "Files to check")
        .icon("warning")
        .sub("What the scan wasn’t sure about, and matches that rest on a name.")
        .route(format!("/page/wittyplay-review?item={library}"))
        .done();
    if games == 0 {
        return Ok(vec![check]);
    }
    if off {
        return Ok(vec![check, off_row()]);
    }
    Ok(vec![
        check,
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

/// The one switch for looking games up online. The first-run step (`choose`) asks with two rows until somebody has
/// chosen, so that how it comes isn't taken for a choice.
fn online_rows(c: &Ctx<'_>) -> Vec<Row> {
    if !c.who.admin {
        return vec![];
    }
    if c.ask.str("choose") == "true" && !c.app.db().is_ok_and(|db| crate::online::is_chosen(&db)) {
        let row = |id: &str, name: &str, sub: &str, op: &str| {
            item(id, "view", name).icon("photo").sub(sub).action(json!({"type": "command", "op": op})).done()
        };
        return vec![
            row("online-yes", "Look up pictures and details online", "Sends what is said above.", "wittyplay:onlineLookups.on"),
            row("online-no", "Don't look anything up", "Nothing is sent.", "wittyplay:onlineLookups.off"),
        ];
    }
    let on = c.app.db().is_ok_and(|db| crate::online::online_on(&db));
    let (op, trailing) = if on { ("wittyplay:onlineLookups.off", "On") } else { ("wittyplay:onlineLookups.on", "Off") };
    vec![
        item("online-lookups", "view", "Look up pictures and details online")
            .icon("photo")
            .trailing(trailing)
            .sub("Off, nothing is sent.")
            .control(switch("", on))
            .action(json!({"type": "command", "op": op}))
            .done(),
    ]
}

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
            .sub("Each console's hardware, credited with its author and license.")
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
