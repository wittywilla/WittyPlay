// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay.consoles`: every console, ready ones first, as tiles that open Settings' page of what
//! this server plays; and what every console item says of its console: its era, its
//! years and what its games came on.

use super::library::era_badge;
use super::{Ctx, Item, Row, item, nav, page};
use crate::api::console_art::picture;
use crate::consoles::{MEDIA_CART, MEDIA_DISC, MEDIA_POCKET, traits_for};
use crate::web::Fail;
use serde_json::json;
use witty::module::SourceAnswer;
use wittyplay_core::consoles::Console;

/// What a console's games came on, in words.
pub fn media_words(media: &str) -> &'static str {
    match media {
        MEDIA_CART => "Cartridge",
        MEDIA_POCKET => "Handheld cartridge",
        MEDIA_DISC => "Disc",
        _ => "",
    }
}

/// When a console was on sale: "1990 to 2003", or "Since 2017" for one still sold.
pub fn years_words(launched: i64, ended: i64) -> String {
    match (launched, ended) {
        (0, _) => String::new(),
        (a, 0) => format!("Since {a}"),
        (a, b) => format!("{a} to {b}"),
    }
}

/// Puts a console's era (a badge), its first year, its years and its media on its item, after what `line` says.
pub fn about(mut it: Item, console: &Console, mut line: Vec<String>) -> Item {
    if let Some(t) = traits_for(console) {
        if let Some(badge) = era_badge(t.era) {
            it = it.badge(badge);
        }
        if t.launched > 0 {
            it = it.set("year", json!(t.launched));
        }
        line.extend([years_words(t.launched, t.ended), media_words(t.media).to_string()].into_iter().filter(|w| !w.is_empty()));
    }
    it.sub(line.join(" · "))
}

/// The page where an administrator installs cores.
const STORE_PAGE: &str = "/page/wittyplay-store";
/// What [`crate::consoles::console_standing`] says of a console with no core installed.
const NEEDS_CORE: &str = "Needs a download";

/// The row on the Games page (`only=ready`) goes when an administrator turns `showConsoles` off; a profile can ask
/// for only the consoles that play here, and `onlyPlayable` (its own choice) says so for all of its
/// lists. The page of what this server plays asks for two groups: those that play (`playing`) and the rest
/// (`rest`), where the need for a core is said once at the top and not on each. With a console, that one alone,
/// for the head of its page.
pub async fn answer(c: &Ctx<'_>) -> Result<SourceAnswer, Fail> {
    let one = c.ask.str("console");
    let settings = c.host.get_settings().await.ok();
    let flag = |key: &str, def: bool, person: bool| {
        let from = settings.as_ref().map(|s| if person { &s.person } else { &s.values });
        from.and_then(|m| m.get(key)).and_then(serde_json::Value::as_bool).unwrap_or(def)
    };
    let mut only = c.ask.str("only");
    if one.is_empty() {
        if only == "ready" && !flag("showConsoles", true, false) {
            return Ok(SourceAnswer::default());
        }
        if flag("onlyPlayable", false, true) {
            only = match only.as_str() {
                "rest" => return Ok(SourceAnswer::default()),
                _ => "ready".into(),
            };
        }
    }
    let offers = match c.app.engine() {
        Ok(e) => e.offers.console_offers(&e.system).await,
        Err(_) => Default::default(),
    };
    let (mut ready, mut rest) = (vec![], vec![]);
    for k in wittyplay_core::consoles::all().iter() {
        if k.hidden || (!one.is_empty() && k.id != one) {
            continue;
        }
        let (ok, how) = crate::consoles::console_standing(c.app, k, offers.get(&k.id).map_or(&[], Vec::as_slice));
        let said = how.is_empty() || (only == "rest" && how == NEEDS_CORE);
        let line = if said { vec![] } else { vec![how] };
        // An administrator's press on one that doesn't play yet goes where it is set up.
        let to = if c.who.admin && (only == "rest" || (!ok && !one.is_empty())) {
            format!("{STORE_PAGE}-console?item={}&name={}", super::online::query_escape(&k.id), super::online::query_escape(&k.name))
        } else {
            "/settings/games-support".into()
        };
        let it = about(item(&k.id, "view", &k.name).icon("game").route(to), k, line).image("backdrop", picture(c.app, &k.id));
        if ok {
            ready.push(it.done());
        } else if only == "rest" {
            rest.push(it.done());
        } else if only != "ready" && only != "playing" {
            rest.push(it.badge("Not yet").done());
        }
    }
    if only == "rest" {
        ready.clear();
    }
    ready.append(&mut rest);
    Ok(page(ready, c.ask.offset, c.ask.limit))
}

/// Said once at the top of what this server plays, while some console waits for a core: what a core is and what to
/// do about it. Nothing when none does, or when the person asked to see only what plays.
pub async fn note(c: &Ctx<'_>) -> Vec<Row> {
    let settings = c.host.get_settings().await.ok();
    if settings.as_ref().and_then(|s| s.person.get("onlyPlayable")).and_then(serde_json::Value::as_bool) == Some(true) {
        return vec![];
    }
    let offers = match c.app.engine() {
        Ok(e) => e.offers.console_offers(&e.system).await,
        Err(_) => Default::default(),
    };
    let waits = wittyplay_core::consoles::all()
        .iter()
        .filter(|k| !k.hidden)
        .any(|k| crate::consoles::console_standing(c.app, k, offers.get(&k.id).map_or(&[], Vec::as_slice)) == (false, NEEDS_CORE.into()));
    if !waits {
        return vec![];
    }
    let it = item("needs-core", "view", "Some consoles need a core first").icon("disc").text("tone", "info");
    let what = "A core is a small free program that plays a console’s games.";
    let it = if c.who.admin {
        it.text(
            "overview",
            format!("{what} Open Cores & emulators, choose a console, then pick “Accept and install” on the core marked Recommended."),
        )
        .trailing("Cores & emulators")
        .action(nav(STORE_PAGE))
    } else {
        it.text("overview", format!("{what} Ask the person who looks after this server to add the ones you want to play."))
    };
    vec![it.done()]
}

/// Where a console's own pages are: how its games play, and for an administrator, adding games and setting it up.
pub async fn links(c: &Ctx<'_>) -> Vec<Row> {
    let id = c.ask.str("console");
    let Some(console) = wittyplay_core::consoles::by_id(&id).filter(|k| crate::consoles::console_known(&k.id)) else { return vec![] };
    let name = super::online::query_escape(&console.name);
    let mut out = vec![
        item("options", "view", "How its games play")
            .icon("settings")
            .sub("Picture, sound, speed, shortcuts and the core’s own options.")
            .route(format!("/page/wittyplay-options?of={id}&name={name}"))
            .done(),
    ];
    out.extend(emulator_options(c, &id, 0).await);
    if let (true, _) = crate::consoles::console_standing(c.app, &console, &[]) {
        let said = crate::weak::speed(c.app, &console, "", false);
        out.insert(0, item("speed", "view", said.title).icon("info").sub(&said.text).done());
    }
    if c.who.admin {
        out.push(
            item("defaults", "view", "What everyone starts with on it")
                .icon("users")
                .sub("How its games play until someone changes it for themselves.")
                .route(format!("/page/wittyplay-defaults?of={id}&name={name}"))
                .done(),
        );
        out.push(
            item("setup", "view", "Add games and set it up")
                .icon("plus")
                .sub("Upload a game or a BIOS file, and choose its core.")
                .route(format!("/page/wittyplay-store-console?item={id}&name={name}"))
                .done(),
        );
    }
    out
}

/// The way to a person's own settings of each standalone emulator that plays this console here, for one game of it or
/// for all.
pub async fn emulator_options(c: &Ctx<'_>, console: &str, game: i64) -> Vec<Row> {
    let Ok(e) = c.app.engine() else { return vec![] };
    let offers = e.offers.console_offers(&e.system).await;
    let ready = offers.get(console).into_iter().flatten().filter(|o| o.ready);
    ready.map(|o| super::emulators::options_row(&o.id, &o.name, game)).collect()
}
