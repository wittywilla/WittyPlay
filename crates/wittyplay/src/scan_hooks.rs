// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the server asks of a games module when it scans (Go's api/scan_identify.go and
//! scan_describe.go, now one call per file): does this file belong to WittyPlay, and what is the
//! game it makes.
//!
//! A module is given a file's name and size, never a path it can open, so what Go read from the
//! file (a header, a disc's volume, a checksum) is not read here. A file is claimed by its
//! extension, and its console is the only one that uses the extension, or the one a folder of the
//! library is named for. Anything else is left without a console, for an administrator to say
//! (`PUT /games/{id}/console`).

use crate::app::App;
use crate::details::Enqueued;
use crate::gameitem::{FIELD_CONSOLE, GAME_KIND, path_base};
use crate::worker::{game_base_name, game_title_of};
use serde_json::json;
use witty::host::HostClient;
use witty::module::{Describe, Described, Identified, Identify};
use witty::{Cx, Problem};
use wittyplay_meta::names::clean_name;

/// The library kind WittyPlay scans.
const LIBRARY_KIND: &str = "games";

/// The id of the scan's console facet in witty.json: the key `scanDescribe` fills in.
const FACET_CONSOLE: &str = "console";

/// The lower-case extension of a name, with its dot.
fn ext_of(name: &str) -> String {
    match path_base(name).rfind('.') {
        Some(i) if i > 0 => path_base(name)[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// The console a file of a library is for, going by its name alone: the only console that uses its
/// extension, or one a folder above it is named for. "" when it can't tell.
pub fn console_by_name(rel: &str) -> String {
    let t = wittyplay_scan::detect::consoles();
    let ext = ext_of(rel);
    let only = t.by_extension(&ext);
    if !only.is_empty() {
        return only.to_string();
    }
    let folders: Vec<&str> = rel.split(['/', '\\']).collect();
    for f in folders.iter().take(folders.len().saturating_sub(1)).rev() {
        let f = f.to_lowercase();
        if let Some(c) = t.list().iter().find(|c| c.id == f || c.name.to_lowercase() == f || c.short.to_lowercase() == f)
            && c.accepts(&ext)
        {
            return c.id.clone();
        }
    }
    String::new()
}

/// Says whether a file belongs to WittyPlay: a games library's file with an extension some console
/// uses, or an archive that may hold one.
pub fn identify(i: &Identify) -> Identified {
    if i.kind != LIBRARY_KIND {
        return Identified::default();
    }
    let ext = ext_of(&i.path);
    let name = path_base(&i.path);
    let known = wittyplay_scan::detect::consoles().known(&ext) || wittyplay_archive::is_archive(name);
    if !known || ext == wittyplay_file::EXT {
        return Identified::default();
    }
    let title = clean_name(&game_base_name(name)).0;
    Identified { claim: true, kind: Some(GAME_KIND.into()), title: (!title.is_empty()).then_some(title), group: None, files: vec![] }
}

/// What a game is, going by its name, and queued to be found out about.
pub async fn describe(app: &App, host: &HostClient, d: &Describe) -> Result<Described, Problem> {
    let it = host.get_item(&d.item, &witty::host::GetItemParams { detail: Some(true), ..Default::default() }).await?;
    let mut out = Described::default();
    let Some(file) = it.files.first() else { return Ok(out) };
    let console = console_by_name(&file.path);
    let console_now = console.clone();
    let (id, library) = (it.id.parse::<i64>().unwrap_or(0), it.library.parse::<i64>().unwrap_or(0));
    let title = clean_name(&game_base_name(path_base(&file.path))).0;
    if !title.is_empty() {
        out.title = Some(title.clone());
    }
    // The facet's id is the key the host files it under (as `wittyplay.console` on the item); "" when the
    // name doesn't say.
    out.fields.insert(FACET_CONSOLE.into(), json!(console));
    // What the game's own `.wittyplay` gives the item, which the sources then leave alone.
    let mut local = vec![];
    if let Some(game) = crate::gameitem::Game::of(&it) {
        let a = crate::sidecar::apply(app, host, &game, &console).await;
        if a.title.is_some() {
            out.title = a.title;
        }
        out.year = a.year.or(out.year);
        out.fields.extend(a.fields);
        local = a.local;
    }
    if id > 0 {
        let files: Vec<String> = it.files.iter().map(|f| f.path.clone()).collect();
        let edited = ["title", "overview", "year"]
            .iter()
            .filter(|f| it.fields.contains_key(&format!("wittyplay.{f}")))
            .map(|f| f.to_string())
            .collect();
        if let Ok(db) = app.db() {
            let _ = wittyplay_scan::store::note_item(&db, library, &file.path, id);
        }
        let row_title = game_title_of(&crate::details::GameRow { path: file.path.clone(), title: title.clone(), ..Default::default() }).0;
        if app.enqueue_game(&Enqueued { item_id: id, library_id: library, console, title: row_title, files, local, edited }).is_ok()
            && let Some(w) = app.worker()
        {
            w.kick();
        }
    }
    // The games index takes the game as it is now described, so a listing doesn't wait for the host to say it changed.
    let mut now = it;
    if let Some(t) = &out.title {
        now.title = t.clone();
    }
    now.year = out.year.or(now.year);
    now.fields.extend(out.fields.iter().filter(|(k, _)| *k != FACET_CONSOLE).map(|(k, v)| (k.clone(), v.clone())));
    if !console_now.is_empty() {
        now.fields.insert(FIELD_CONSOLE.into(), json!(console_now));
    }
    crate::gameindex::note_item(app, &now);
    Ok(out)
}

/// The module's handler for the server's describe call.
pub async fn on_describe(app: std::sync::Arc<App>, cx: Cx, d: Describe) -> Result<Described, Problem> {
    describe(&app, cx.host_as_module(), &d).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files are claimed by what their names say, and only in games libraries (Go
    /// TestIdentifyClaims).
    #[test]
    fn claims_by_name() {
        let id = |kind: &str, path: &str| {
            identify(&Identify { library: "1".into(), kind: kind.into(), path: path.into(), ..Default::default() })
        };
        let a = id("games", "snes/Alpha Quest (USA).sfc");
        assert!(a.claim);
        assert_eq!((a.kind.as_deref(), a.title.as_deref()), (Some("game"), Some("Alpha Quest")));
        assert!(!id("movies", "snes/Alpha Quest.sfc").claim);
        assert!(!id("games", "snes/readme.txt").claim);
        assert!(!id("games", "pictures.wittyplay").claim);
        assert_eq!(console_by_name("snes/Alpha Quest.sfc"), "snes");
        assert_eq!(console_by_name("a/b.sfc"), "snes");
        assert_eq!(console_by_name("x/nonsense.zzz"), "");
    }
}
