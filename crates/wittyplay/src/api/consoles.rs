// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The consoles this server plays, as every client lists them (`GET /games/consoles`), how a client
//! can connect to a game (`GET /games/modes`), and the standalone emulators set up for a game
//! (`GET /games/{id}/emulators`). Go's api/consoles.go.

use super::AppState;
use crate::app::App;
use crate::consoles::{ConsoleView, console_views, hide_custom};
use crate::web::{Done, Fail, Who, done, first, path_int};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use witty::host::{GetItemParams, HostClient, Item, ListItemsParams};
use witty::web::{HeaderMap, Path, Query, Response, Router, get};
use witty::{Cx, Problem};
use wittyplay_core::consoles::by_id;
use wittyplay_stream::ClientKind;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/consoles", get(consoles)).route("/games/modes", get(modes)).route("/games/{id}/emulators", get(emulators))
}

/// The console a game item is for (its `console` field).
pub fn item_console(it: &Item) -> String {
    ["wittyplay.console", "console"].iter().find_map(|k| it.fields.get(*k).and_then(Value::as_str)).unwrap_or_default().to_string()
}

/// Counts one library's games by console, as this person sees them: the host counts nothing, so
/// they are counted here, a page at a time.
pub async fn library_counts(host: &HostClient, library: &str) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let mut cursor: Option<String> = None;
    for _ in 0..50 {
        let q = ListItemsParams {
            library: Some(library.into()),
            kind: Some("game".into()),
            limit: Some(500),
            cursor: cursor.clone(),
            ..Default::default()
        };
        let Ok(page) = host.list_items(&q).await else { return out };
        for it in &page.items {
            let c = item_console(it);
            if !c.is_empty() {
                *out.entry(c).or_insert(0) += 1;
            }
        }
        match page.next {
            Some(n) if !n.is_empty() => cursor = Some(n),
            _ => break,
        }
    }
    out
}

/// `GET /games/consoles`: every console, for anyone signed in. `?library=<id>` counts that
/// library's games for each; without it, each console's games across every games library this
/// profile can see.
pub async fn do_consoles(app: &App, host: &HostClient, who: &Who, library: Option<&str>) -> Done {
    let mut views: Vec<ConsoleView> = console_views(app, host).await;
    if !who.admin {
        hide_custom(&mut views);
    }
    match library.filter(|l| !l.is_empty() && *l != "0") {
        Some(id) => {
            let counts = library_counts(host, id).await;
            for v in &mut views {
                v.count = counts.get(&v.console.id).copied().unwrap_or(0);
            }
        }
        None => {
            // Which library each console opens: the one with the most of its games.
            let mut totals: HashMap<String, i64> = HashMap::new();
            let mut homes: HashMap<String, (i64, String)> = HashMap::new();
            if let Ok(libs) = host.list_libraries().await {
                for lib in libs.libraries.iter().filter(|l| l.kind == "games") {
                    for (c, n) in library_counts(host, &lib.id).await {
                        *totals.entry(c.clone()).or_insert(0) += n;
                        let best = homes.entry(c).or_insert((0, String::new()));
                        if n > best.0 {
                            *best = (n, lib.id.clone());
                        }
                    }
                }
            }
            for v in &mut views {
                v.total_games = totals.get(&v.console.id).copied().unwrap_or(0);
                if let Some((_, l)) = homes.get(&v.console.id) {
                    v.library = l.clone();
                }
            }
        }
    }
    Ok((200, serde_json::to_value(&views).map_err(|e| Fail::failed("the answer could not be written", e))?))
}

/// Only a browser says it is one, so a mode that needs a browser never reaches an app that hasn't
/// heard of this field.
pub fn game_client(v: &str) -> ClientKind {
    if v == "browser" { ClientKind::Browser } else { ClientKind::Native }
}

/// `GET /games/modes?client=browser` says how a kind of client can connect to a game here.
pub fn do_modes(app: &App, client: &str, reached: &str) -> Done {
    let kind = game_client(client);
    let name = if kind == ClientKind::Browser { "browser" } else { "native" };
    let reach = wittyplay_stream::net::reached_ip(reached);
    let modes = app.engine()?.mgr.modes_at(kind, &reach);
    Ok((200, json!({"client": name, "modes": modes})))
}

/// The game a route's `{id}` names, if the person may see it: the server is asked as them.
pub async fn game_from_route(host: &HostClient, id: &str) -> Result<Item, Fail> {
    if path_int(id, "id").is_err() {
        return Err(Fail::not_found("not found"));
    }
    match host.get_item(id, &GetItemParams::default()).await {
        Ok(it) if it.kind == "game" => Ok(it),
        _ => Err(Fail::not_found("not found")),
    }
}

/// `GET /games/{id}/emulators` lists the standalone emulators set up to play this game. It's what a
/// game's page asks before offering "Play with ...", so it never fails for a game the person can
/// see: with the emulators off or none installed, the list is empty.
pub async fn do_emulators(app: &App, host: &HostClient, id: &str) -> Done {
    let it = game_from_route(host, id).await?;
    let cid = item_console(&it);
    let c = by_id(&cid);
    let Some(c) = c.filter(|_| cid != "rig") else { return Err(Fail::not_found("not found")) };
    let e = app.engine()?;
    let out = e.offers.for_console(&c.id, &e.system).await;
    Ok((200, json!({"emulators": out})))
}

async fn consoles(witty::web::State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    Ok(done(do_consoles(&app, cx.host(), &who, first(&q, "library")).await))
}

async fn modes(
    witty::web::State(app): AppState,
    cx: Cx,
    headers: HeaderMap,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    Who::of(&cx)?;
    let reached = headers.get(wittyplay_stream::wsv2::REACHED_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    Ok(done(do_modes(&app, first(&q, "client").unwrap_or_default(), reached)))
}

async fn emulators(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Who::of(&cx)?;
    Ok(done(do_emulators(&app, cx.host(), &id).await))
}

#[cfg(test)]
mod tests {
    use super::{do_consoles, do_emulators, do_modes};
    use crate::engine::coretest::{Games, game, put_cores, set_card, test_app};
    use crate::testhost::serve;
    use crate::web::Who;
    use serde_json::json;
    use wittyplay_stream::gpu::GpuProbe;

    /// GET /games/consoles: the apps read it, so its shape stays the server's. Everyone sees whether
    /// a console plays; only an administrator sees the custom cores and the defaults.
    #[tokio::test]
    async fn the_consoles_list() {
        let dir = tempfile::tempdir().unwrap();
        let app = test_app(dir.path());
        set_card(&app, GpuProbe { name: "A card".into(), ..GpuProbe::default() });
        put_cores(&app, &["fceumm"]);
        app.set_config("gamingCores", Some(&json!({"nes": "fceumm"}))).unwrap();
        let (_d, host) = serve(Games::of(vec![game(7, 4, "nes"), game(8, 5, "nes"), game(9, 5, "nes")])).await;
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let other = Who { id: 2, ..Default::default() };

        let (status, v) = do_consoles(&app, &host, &other, None).await.unwrap();
        assert_eq!(status, 200);
        let list = v.as_array().unwrap();
        assert!(list.iter().all(|c| c["id"] != "wittytest"), "the test console is listed");
        let nes = list.iter().find(|c| c["id"] == "nes").unwrap();
        for k in [
            "id",
            "name",
            "installed",
            "ready",
            "pad",
            "coreSupport",
            "coreAbout",
            "era",
            "capabilities",
            "shelf",
            "logoName",
            "totalGames",
        ] {
            assert!(nes.get(k).is_some(), "nes has no {k}: {nes}");
        }
        assert_eq!(nes["ready"], true);
        assert_eq!(nes["playsOn"], "fceumm");
        assert_eq!(nes["totalGames"], 3);
        assert!(nes.get("defaultCore").is_none());

        // An administrator sees the default; one library's games are counted.
        let (_, v) = do_consoles(&app, &host, &admin, Some("5")).await.unwrap();
        let list = v.as_array().unwrap();
        let nes = list.iter().find(|c| c["id"] == "nes").unwrap();
        assert_eq!((nes["defaultCore"].as_str(), nes["count"].as_i64(), nes.get("totalGames")), (Some("fceumm"), Some(2), None), "{nes}");
        let snes = list.iter().find(|c| c["id"] == "snes").unwrap();
        assert!(snes["ready"] == false && snes["reason"] == "core", "snes with no core: {snes}");
    }

    /// How a client connects, and the emulators for a game: none set up here.
    #[tokio::test]
    async fn modes_and_emulators() {
        let dir = tempfile::tempdir().unwrap();
        let app = test_app(dir.path());
        let (_, v) = do_modes(&app, "browser", "").unwrap();
        assert!(v["client"] == "browser" && v["modes"].is_array(), "{v}");
        assert_eq!(do_modes(&app, "anything", "").unwrap().1["client"], "native");
        let (_d, host) = serve(Games::of(vec![game(7, 4, "nes")])).await;
        assert_eq!(do_emulators(&app, &host, "7").await.unwrap(), (200, json!({"emulators": []})));
        assert_eq!(do_emulators(&app, &host, "99").await.unwrap_err().status, 404, "a game nobody may see");
    }
}
