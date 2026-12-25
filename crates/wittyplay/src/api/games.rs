// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Getting a game ready and starting it.
//!
//! What a game starts with (which core, which settings) is decided by a [`crate::play::plan::Planner`]; these
//! routes get the file ready, put the game under a server session and start it.

use super::AppState;
use super::seats::{device_name, note_game_started, person_name};
use crate::api::options::over_options;
use crate::app::App;
use crate::custom::audit_core;
use crate::decide::note_core_play;
use crate::gameitem::{Game, personal_game, route_game};
use crate::personal::note_game_played;
use crate::play::game::{RIG_CONSOLE, caller};
use crate::play::live::{BeginError, LiveGame, SESSION_REFUSED, abandon_session, begin_session, follow_session};
use crate::play::plan::Plan;
use crate::play::prepare::{
    Checked3ds, Held, NEW_3DS, bring, encrypted_message, item_discs, prepare_3ds, prepare_game, stage_for_room, wanted, with_option,
};
use crate::play::reach;
use crate::play::seats::SeatGame;
use crate::web::{Done, Fail, Who, body, done};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use witty::Cx;
use witty::host::HostClient;
use witty::web::{HeaderMap, IntoResponse, Path, Response, Router, State, header, post};
use wittyplay_archive::is_archive;
use wittyplay_core::consoles::Console;
use wittyplay_stream::{Error as StreamError, Options};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/{id}/prepare", post(prepare_route)).route("/games/{id}/play", post(play_route))
}

/// The file in a game's archive someone chose to play, or "" to choose by the rules.
pub fn item_entry(app: &App, g: &Game) -> String {
    if g.path().is_empty() {
        return String::new();
    }
    let db = app.db().ok();
    wittyplay_scan::store::entry(db.as_deref(), g.library, &crate::beside::scan_path(app, g))
}

/// Refreshes what the unpacked games may take and which version of a game an archive holds goes by.
pub async fn archive_settings(app: &App, host: &HostClient) {
    let gb: i64 =
        app.settings.text(host, "gamingUnpackGB", "").await.parse().ok().filter(|n| *n >= 1).unwrap_or(crate::play::DEFAULT_UNPACK_GB);
    app.play.unpack_limit.store(gb << 30, std::sync::atomic::Ordering::Relaxed);
    crate::api::library::regions::use_orders(app, host).await;
}

/// POST /games/{id}/prepare: gets a game ready without waiting for it, and says how that's going, so a client can
/// show progress for a big game or a slow unpack. Call it again to follow it (about once a second). Starting a game
/// works without it: POST play simply takes as long as this does.
pub async fn do_prepare_game(app: &App, host: &HostClient, module: &HostClient, who: &Who, id: &str) -> Done {
    let game = personal_game(host, route_game(id)?).await?;
    get_ready(app, host, module, who, &game, Duration::ZERO).await
}

/// Gets a game ready, waiting up to `most` for it (woken when each part ends), and says how that is going: 200 with
/// a [`wittyplay_archive::Status`], or the refusal playing it would be met with. First its files are brought here,
/// then an archive is unpacked.
pub async fn get_ready(app: &App, host: &HostClient, module: &HostClient, who: &Who, game: &Game, most: Duration) -> Done {
    let until = Instant::now() + most;
    let plan = match app.play.planner().plan(app, host, who, game).await {
        Ok(p) => p,
        Err(r) => return Ok(r.answer()),
    };
    let c = &plan.console;
    archive_settings(app, host).await;
    let want = wanted(app, host, game).await?;
    let all = app.play.fetched(app).map_err(|e| Fail::new(500, "PLAY500", e))?;
    let mut st = all.wait(module, &want, most).await;
    // Held while its archives are unpacked from it.
    let local = if st.state == "ready" { all.here(&want) } else { None };
    if let Some(local) = &local {
        let cache = app.play.archives(app).map_err(|e| Fail::new(500, "PLAY500", e))?;
        // Each disc in an archive has to be there. What's said is of the first that isn't.
        for (path, entry) in &archives_of(app, game, c) {
            let path = local.path(path);
            st = cache.wait_entry(&path, c, entry, game.library, until.saturating_duration_since(Instant::now())).await;
            if st.state != "ready" {
                break;
            }
        }
    }
    if !st.error.is_empty() {
        return Err(Fail::new(422, "PLAY422", st.error));
    }
    Ok((200, serde_json::to_value(st).unwrap_or(Value::Null)))
}

/// The archives a game is played from, by the server's names, each with the file chosen in it: one for each disc, or
/// its own.
fn archives_of(app: &App, game: &Game, console: &Console) -> Vec<(String, String)> {
    let discs = item_discs(game);
    if discs.len() > 1 && console.accepts(".m3u") {
        return discs.into_iter().filter(|d| is_archive(&d.path)).map(|d| (d.path, String::new())).collect();
    }
    if is_archive(game.path()) { vec![(game.path().to_string(), item_entry(app, game))] } else { vec![] }
}

/// For a game that isn't ready, how getting it ready is going, with an empty state when nobody has asked for it yet.
/// `None` for a game that can start at once. It starts nothing.
pub async fn unpacking(app: &App, host: &HostClient, game: &Game) -> Option<wittyplay_archive::Status> {
    let console = wittyplay_core::consoles::by_id(&game.console)?;
    let want = wanted(app, host, game).await.ok()?;
    let all = app.play.fetched(app).ok()?;
    let Some(local) = all.here(&want) else {
        return Some(all.status(&want).unwrap_or_default());
    };
    let cache = app.play.archives(app).ok()?;
    let of = |(path, entry): &(String, String)| cache.status_entry(&local.path(path), &console, entry, game.library).unwrap_or_default();
    archives_of(app, game, &console).iter().map(of).find(|s| s.state != "ready")
}

/// Says this person starting a game would go over the limit (`gamingMaxSessions`). Their own game doesn't count,
/// since starting another ends it. It's only there so that nobody unpacks or patches a game with nowhere to run
/// it: the manager's own limits are still checked as it starts.
pub async fn games_full(app: &App, host: &HostClient, user: i64) -> bool {
    let limit: usize = app.settings.text(host, "gamingMaxSessions", "2").await.parse().unwrap_or(2);
    let mut running = app.play.manager.count();
    if app.play.manager.for_user(user).is_some() {
        running = running.saturating_sub(1);
    }
    running >= limit
}

/// What `POST /games/{id}/play` takes.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PlayBody {
    resume: bool,
    /// `browser`, or anything else for a native app.
    client: String,
    /// With default settings, no cheats and no patches.
    #[serde(rename = "safeMode")]
    safe_mode: bool,
    /// What's starting it, for "Continue here" on the account's other devices.
    device: String,
}

/// What the request said of itself that the routes read.
#[derive(Debug, Default, Clone)]
pub struct Req {
    /// The address the server was reached by (`reach::reached`).
    pub reached: String,
    /// The device's own words for itself, from its user agent.
    pub user_agent: String,
}

impl Req {
    /// From a request's headers.
    pub fn of(h: &HeaderMap) -> Req {
        Req { reached: reach::reached(h), user_agent: h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").to_string() }
    }
}

/// Gives the game's room its file, which may be a copy made for it.
async fn room_game(app: &App, held: &Held, opts: &mut Options) -> Result<(), String> {
    let rom = stage_for_room(app, FsPath::new(&opts.rom), held).await?;
    opts.rom = rom.to_string_lossy().into_owned();
    if !held.is_empty() {
        let (before, held) = (opts.cleanup.take(), held.clone());
        opts.cleanup = Some(Arc::new(move || {
            if let Some(f) = &before {
                f();
            }
            held.finish();
        }));
    }
    Ok(())
}

/// POST /games/{id}/play: starts a game. `host` acts as the person; `module` is the host as the module itself,
/// which the game's session outlives the request with.
pub async fn do_play_game(app: &Arc<App>, host: &HostClient, module: &HostClient, who: &Who, id: &str, raw: &[u8], req: &Req) -> Done {
    let game = personal_game(host, route_game(id)?).await?;
    let b: PlayBody = body(raw, 1 << 20)?;
    if game.console == RIG_CONSOLE {
        // A rig's game runs on that PC, not here: see POST /rigs/games/{id}/play.
        return Ok((409, json!({"error": "This game plays on your own PC, not on this server.", "rig": true})));
    }
    let began = std::time::Instant::now();
    let planner = app.play.planner();
    let mut plan = match planner.plan(app, host, who, &game).await {
        Ok(p) => p,
        Err(r) => return Ok(r.answer()),
    };
    std::fs::create_dir_all(&plan.system_dir).map_err(|e| Fail::new(500, "PLAY500", e.to_string()))?;
    if let Err(e) = planner.configure(app, host).await {
        return Err(Fail::new(503, "PLAY503", e));
    }
    if let Err(e) = crate::planner::rooms_ready(app).await {
        return Err(Fail::new(503, "PLAY503", e));
    }
    // Full is full, whatever the game. Unpacking it, copying it and applying its patches would all be for nothing.
    if games_full(app, host, who.id).await {
        return Err(Fail::new(503, "PLAY503", StreamError::Busy.to_string()));
    }
    archive_settings(app, host).await;
    // Whoever asked may go: the unpack carries on for next time.
    let cancel = CancellationToken::new();
    let _gone = cancel.clone().drop_guard();
    let held = Held::default();
    let local = match bring(app, host, module, &game, &held).await {
        Ok(l) => l,
        Err(e) => {
            held.finish();
            return Err(e.into());
        }
    };
    let rom = match prepare_game(app, &cancel, &game, &local, &plan.console, &item_entry(app, &game), &held).await {
        Ok(r) => r,
        Err(e) => {
            held.finish();
            return Err(Fail::new(422, "PLAY422", e));
        }
    };
    let (rom, new_only) = match prepare_3ds(app, rom, &plan.console) {
        Checked3ds::Ready { rom, new_only } => (rom, new_only),
        Checked3ds::Encrypted => {
            held.finish();
            return Ok((422, json!({"error": encrypted_message(), "encrypted": true, "console": plan.console.id})));
        }
        Checked3ds::Failed(e) => {
            held.finish();
            return Err(Fail::new(422, "PLAY422", e));
        }
    };
    let why = wittyplay_core::encrypted::refusal(&rom.to_string_lossy(), &plan.console.id);
    if !why.is_empty() {
        held.finish();
        return Err(Fail::new(422, "PLAY422", why));
    }
    if let Err(r) = planner.adjust(app, host, &mut plan, &rom).await {
        held.finish();
        return Ok(r.answer());
    }
    if new_only {
        // A game made for the New 3DS won't start on the older model, which is what cores are out of the box. A
        // core with no such option refuses the key and carries on.
        plan.core_options = with_option(&plan.core_options, NEW_3DS.0, NEW_3DS.1);
        for f in &mut plan.fallbacks {
            f.options = with_option(&f.options, NEW_3DS.0, NEW_3DS.1);
        }
    }
    tracing::debug!(cat = "games", item = game.id, console = %plan.console.id, core = %plan.core_id, seconds = began.elapsed().as_secs_f64(), "game prepared");
    // The server counts it from here: its screen time, play time and "playing now". If it says no, nothing starts.
    let hid = match begin_session(host, app.person_id(who.id), &game.id.to_string(), &game.title).await {
        Ok(h) => h,
        Err(e) => {
            held.finish();
            return Err(match e {
                BeginError::Refused => Fail::new(403, "PLAY403", SESSION_REFUSED),
                BeginError::Failed(_) => Fail::new(503, "PLAY503", "This game could not start: the server didn't answer. Try again."),
            });
        }
    };
    let mut opts = Options::default();
    opts.user_id = who.id;
    opts.item_id = game.id;
    opts.title = game.title.clone();
    opts.rom = rom.to_string_lossy().into_owned();
    opts.save_dir = app.save_dir(who.id, game.id)?.to_string_lossy().into_owned();
    opts.resume = b.resume;
    opts.quality = crate::api::performance::gaming_setting(app, host, "gamingQuality", "").await;
    opts.prefer_devices = wittyplay_core::controls::pad_for(&plan.console.id).prefer_devices.clone();
    plan.fill(&mut opts);
    if !held.is_empty() {
        let held = held.clone();
        opts.cleanup = Some(Arc::new(move || held.finish()));
    }
    planner.settings(app, host, who, &game, &mut opts, b.safe_mode).await;
    if plan.software {
        // Over whatever anyone chose: without these, the core asks for a graphics card that isn't here.
        opts.core_options = over_options(&opts.core_options, &plan.cpu_options);
    }
    // Last, the file the room is given: it may be another one than the library's by now.
    if let Err(e) = room_game(app, &held, &mut opts).await {
        held.finish();
        abandon_session(module, &hid).await;
        return Err(Fail::new(422, "PLAY422", e));
    }
    let sess = match app.play.manager.start(opts).await {
        Ok(s) => s,
        Err(err) => {
            held.finish(); // it may never have got as far as a session that would
            abandon_session(module, &hid).await;
            return match err {
                StreamError::Busy | StreamError::GpuBusy => Err(Fail::new(503, "PLAY503", err.to_string())),
                // Nothing here can draw this game: said as it is, and not held against the core, which plays
                // everything else.
                StreamError::NoPicture(text) => {
                    tracing::info!(cat = "games", item = game.id, game = %game.title, core = %plan.core_id, why = %text, "a game this server can't draw");
                    Ok((409, json!({"error": text, "reason": "gpu", "needsGpu": true, "console": plan.console.id})))
                }
                err => {
                    tracing::warn!(cat = "games", item = game.id, game = %game.title, console = %plan.console.id, core = %plan.core_id, err = %err, "could not start a game");
                    // Recorded against the core, so that one console that can't run here never takes every other
                    // game off the server with it.
                    match planner.start_failed(app, host, who, &plan, &game, &err.to_string()).await {
                        Some(r) => Ok(r.answer()),
                        None => Err(Fail::new(500, "PLAY500", format!("This game could not start. {err}"))),
                    }
                }
            };
        }
    };
    let stop = {
        let s = sess.clone();
        Arc::new(move || {
            let s = s.clone();
            tokio::spawn(async move { s.stop().await });
        })
    };
    let ended = {
        let s = sess.clone();
        async move { s.done().await }
    };
    follow_session(app, module.clone(), LiveGame { host: hid, sid: sess.id().to_string(), user: who.id, item: game.id, stop }, ended);
    watch_core_play(app, module, who, &plan, &sess, game.id);
    tracing::info!(cat = "games", session = %sess.id(), item = game.id, game = %game.title, console = %plan.console.id, core = %plan.core_id, gpu = plan.gpu, software = plan.software, resume = b.resume, "game started");
    let host_name = person_name(app, host, who.id).await;
    note_game_started(
        app,
        &sess,
        who.id,
        &host_name,
        &device_name(&b.device, &req.user_agent),
        SeatGame { item: game.id, title: game.title.clone(), console: plan.console.id.clone(), players: 0 },
    );
    if let Err(e) = note_game_played(app, who.id, game.id) {
        tracing::warn!(cat = "games", session = %sess.id(), err = %e.message, "recording a play");
    }
    Ok((201, super::play::with_modes(app, &sess, &b.client, &req.reached)))
}

/// Notes a game started on a core, waits for it to end and notes how it did.
fn watch_core_play(app: &Arc<App>, module: &HostClient, who: &Who, plan: &Plan, sess: &Arc<wittyplay_stream::Session>, item: i64) {
    if plan.core_id.is_empty() || plan.core_id == "test" {
        return;
    }
    let (app, module, who, sess) = (app.clone(), module.clone(), who.clone(), sess.clone());
    let (core, custom) = (plan.core_id.clone(), plan.custom_core);
    note_core_play(&app, &core, item, 1, 0, 0.0, "");
    tokio::spawn(async move {
        let start = std::time::Instant::now();
        sess.done().await;
        let fail = sess.failure();
        let seconds = start.elapsed().as_secs_f64();
        if !fail.is_empty() && custom {
            audit_core(&module, &who, "use-failed", &core, &format!("item {item}, after {} seconds: {fail}", seconds as i64)).await;
        }
        note_core_play(&app, &core, item, 0, i64::from(!fail.is_empty()), seconds, &fail);
    });
}

macro_rules! signed_in {
    ($app:expr, $cx:expr) => {
        match caller(&$app, &$cx) {
            Ok(w) => w,
            Err(f) => return f.into_response(),
        }
    };
}

async fn prepare_route(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Response {
    let who = signed_in!(app, cx);
    done(do_prepare_game(&app, cx.host(), cx.host_as_module(), &who, &id).await)
}

async fn play_route(State(app): AppState, cx: Cx, Path(id): Path<String>, h: HeaderMap, raw: Bytes) -> Response {
    let who = signed_in!(app, cx);
    done(do_play_game(&app, cx.host(), cx.host_as_module(), &who, &id, &raw, &Req::of(&h)).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::online::playing_now;
    use crate::api::play::{do_get_play, do_play_action, do_play_stats, do_stop_play};
    use crate::api::saves::{do_import_battery, do_list_saves};
    use crate::api::seats::{do_leave_seat, do_move_seat, do_play_invite, do_play_join, do_play_room, do_play_seats};
    use crate::api::shots::{do_delete_shot, do_get_shot, do_keep_screenshot};
    use crate::play::testkit::{archive_worker, game, run_games, setup, wait_for, write_zip};
    use std::sync::atomic::Ordering;

    fn who(id: i64, profile: &str) -> Who {
        Who { id, profile: profile.into(), ..Default::default() }
    }

    fn body(v: Value) -> Vec<u8> {
        serde_json::to_vec(&v).unwrap()
    }

    /// A game in an archive is unpacked once, and prepare says how that goes; with no core for its console, it says
    /// so before unpacking anything.
    #[tokio::test]
    async fn prepare() {
        archive_worker();
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("Game.wittytest");
        std::fs::write(&plain, b"a test game").unwrap();
        let packed = dir.path().join("Packed.zip");
        write_zip(&packed, "Packed.wittytest", b"a test game in a zip");
        let snes_zip = dir.path().join("Snes.zip");
        write_zip(&snes_zip, "Snes.sfc", &[0; 1024]);
        let p = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let (_d, _s, app, host, _live) = setup(vec![
            game(7, "wittytest", &p(&plain)),
            game(8, "wittytest", &p(&packed)),
            game(9, "snes", &p(&snes_zip)),
            game(10, "nosuch", &p(&plain)),
            game(11, "rig", &p(&plain)),
        ])
        .await;
        let app = Arc::new(app);
        let me = who(3, "adult");
        let mut said = Value::Null;
        for _ in 0..200 {
            let (s, v) = do_prepare_game(&app, &host, &host, &me, "7").await.unwrap();
            assert_eq!(s, 200, "{v}");
            said = v;
            if said["state"] == "ready" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(said["state"] == "ready" && said["total"] == 11 && said["done"] == 11, "not packed: {said}");
        assert_eq!(do_prepare_game(&app, &host, &host, &me, "10").await.unwrap().0, 404, "a console this server doesn't play");
        let (s, v) = do_prepare_game(&app, &host, &host, &me, "9").await.unwrap();
        assert!(s == 409 && v["needCore"] == true, "no core: {v}");
        let (s, v) = do_play_game(&app, &host, &host, &me, "11", b"{}", &Req::default()).await.unwrap();
        assert!(s == 409 && v["rig"] == true, "a rig's game: {v}");
        let mut state = String::new();
        for _ in 0..200 {
            let (s, v) = do_prepare_game(&app, &host, &host, &me, "8").await.unwrap();
            state = v["state"].as_str().unwrap_or("").to_string();
            if s != 200 || state == "ready" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(state, "ready", "unpacking");
    }

    /// The whole of playing, with the real runner and its test core: starting a game as a host session, the game's
    /// routes, saving, someone joining with a code, rooms, screenshots, the connection limits, and the server ending
    /// the game.
    #[tokio::test(flavor = "multi_thread")]
    async fn playing_a_game() {
        archive_worker();
        let dir = tempfile::tempdir().unwrap();
        let rom = dir.path().join("Game.wittytest");
        std::fs::write(&rom, b"a test game").unwrap();
        let packed = dir.path().join("Packed.zip");
        write_zip(&packed, "Packed.wittytest", b"a test game in a zip");
        let p = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let (_d, _s, app, host, live) = setup(vec![game(7, "wittytest", &p(&rom)), game(8, "wittytest", &p(&packed))]).await;
        run_games(&app);
        let app = Arc::new(app);
        let req = Req::default();
        let (me, pat, kira, kit) = (who(3, "adult"), who(9, "adult"), who(5, "kids"), who(4, "adult"));
        let play = |b: Value| {
            let (app, host, me, req) = (app.clone(), host.clone(), me.clone(), req.clone());
            async move { do_play_game(&app, &host, &host, &me, "7", &body(b), &req).await }
        };

        // The server says no: nothing starts.
        live.0.refuse.store(true, Ordering::SeqCst);
        assert_eq!(play(json!({})).await.unwrap_err().status, 403, "refused by the server");
        assert_eq!(app.play.manager.count(), 0, "a game started that the server refused");
        live.0.refuse.store(false, Ordering::SeqCst);

        let (s, info) = play(json!({"device": "Living room TV", "client": "browser"})).await.unwrap();
        assert_eq!(s, 201, "{info}");
        assert!(info["itemId"] == 7 && info["console"] == "wittytest" && !info["modes"].as_array().unwrap().is_empty(), "info: {info}");
        let sid = info["id"].as_str().unwrap().to_string();
        {
            let started = live.0.started.lock().unwrap();
            assert!(
                started.len() == 1 && started[0].person == "3" && started[0].item.as_deref() == Some("7") && started[0].title == "Game 7",
                "the host session: {started:?}"
            );
        }
        assert_eq!(do_get_play(&app, &me, &sid, "", "").unwrap().0, 200);
        assert_eq!(do_get_play(&app, &pat, &sid, "", "").unwrap_err().status, 404, "someone else's game");
        assert_eq!(crate::api::play::do_games_playing(&app, &me).unwrap()["device"], "Living room TV");
        assert!(crate::api::play::do_games_playing(&app, &pat).is_none(), "playing nothing");
        assert_eq!(playing_now(&app, 3), Some((7, "Game 7".to_string())));

        // Saving, and what a person does to their game.
        let act = |who: Who, b: Value| {
            let (app, sid) = (app.clone(), sid.clone());
            async move { do_play_action(&app, &who, &sid, &body(b)).await }
        };
        assert_eq!(act(me.clone(), json!({"type": "save", "slot": 1})).await.unwrap().0, 200);
        assert_eq!(act(me.clone(), json!({"type": "nonsense"})).await.unwrap_err().status, 400, "unknown action");
        let saves = |u: Who| {
            let (app, host) = (app.clone(), host.clone());
            async move { do_list_saves(&app, &host, &u, "7").await.unwrap().1.to_string() }
        };
        assert!(saves(me.clone()).await.contains(r#""slot":1"#), "saves after saving");
        // A save with a name keeps it; one over the limit is refused; a quick save into the same slot (no name)
        // leaves no stale name on the new state.
        assert_eq!(act(me.clone(), json!({"type": "save", "slot": 2, "name": "  Before\nthe boss  "})).await.unwrap().0, 200);
        let s = saves(me.clone()).await;
        assert!(s.contains(r#""slot":2"#) && s.contains(r#""name":"Before the boss""#), "the save's name: {s}");
        assert_eq!(
            act(me.clone(), json!({"type": "save", "slot": 3, "name": "x".repeat(81)})).await.unwrap_err().status,
            400,
            "a name too long"
        );
        assert_eq!(act(me.clone(), json!({"type": "save", "slot": 2})).await.unwrap().0, 200);
        assert!(!saves(me.clone()).await.contains(r#""name""#), "a quick save kept the old state's name");
        assert_eq!(do_import_battery(&app, &host, &me, "7", b"sram").await.unwrap_err().status, 409, "a battery save while playing");
        assert_eq!(do_play_stats(&app, &me, &sid).unwrap().0, 200);

        // Someone joins with a code; someone whose limits hide the game can't.
        assert_eq!(do_play_invite(&app, &pat, &sid).unwrap_err().status, 404, "a code from someone else");
        let (s, inv) = do_play_invite(&app, &me, &sid).unwrap();
        let code = inv["code"].as_str().unwrap().to_string();
        assert!(s == 200 && code.len() == 4, "invite: {inv}");
        live.0.hidden.lock().unwrap().push("7".into());
        let hidden = do_play_join(&app, &host, &kira, &body(json!({"code": code}))).await;
        live.0.hidden.lock().unwrap().clear();
        assert_eq!(hidden.unwrap_err().status, 403, "a profile the game is hidden from joined");
        assert_eq!(do_play_join(&app, &host, &pat, &body(json!({"code": "ZZZZ"}))).await.unwrap_err().status, 404, "a wrong code");
        let (s, j) = do_play_join(&app, &host, &pat, &body(json!({"code": code.to_lowercase()}))).await.unwrap();
        assert!(s == 200 && j["seat"] == 1 && j["host"] == "willow" && j["userId"] == 9, "join: {j}");
        assert_eq!(do_get_play(&app, &pat, &sid, "", "").unwrap().0, 200, "watching a game joined");
        assert_eq!(act(pat.clone(), json!({"type": "reset"})).await.unwrap_err().status, 404, "someone who joined reset the host's game");
        assert_eq!(do_stop_play(&app, &pat, &sid, None).await.unwrap_err().status, 404, "someone who joined stopped the host's game");
        let (s, v) = do_play_seats(&app, &pat, &sid).unwrap();
        assert!(s == 200 && v.get("code").is_none_or(|c| c.is_null() || c == ""), "seats as a guest of the game: {v}");
        let (s, v) = do_move_seat(&app, &me, &sid, "9", &body(json!({"seat": 3}))).unwrap();
        assert!(s == 200 && v.to_string().contains(r#""seat":3"#), "moving a player: {v}");
        // Two people: the starter hands Pat the first player and takes theirs, then takes it back.
        let v = do_move_seat(&app, &me, &sid, "9", &body(json!({"seat": 0}))).unwrap().1;
        assert!(v["host"]["seat"] == 3 && v["seats"][0]["seat"] == 0, "handing over the first player: {v}");
        assert_eq!(app.play.seats.seating(&sid), [(pat.id, Some(0)), (me.id, Some(3))]);
        assert_eq!(do_stop_play(&app, &pat, &sid, None).await.unwrap_err().status, 404, "player 1 ended someone else's game");
        let v = do_move_seat(&app, &me, &sid, "me", &body(json!({"seat": 0}))).unwrap().1;
        assert!(v["host"]["seat"] == 0 && v["seats"][0]["seat"] == 3, "taking it back: {v}");
        assert_eq!(do_move_seat(&app, &me, &sid, "9", &body(json!({"seat": 8}))).unwrap_err().status, 400, "no such player");
        assert_eq!(playing_now(&app, 9).map(|p| p.0), Some(7), "someone who joined isn't playing");
        assert_eq!(do_leave_seat(&app, &kit, &sid, "9").unwrap_err().status, 404, "someone outside the game freed a seat");
        // `me` is whoever asks: someone outside has no seat to give up, and it never names another's.
        assert_eq!(do_leave_seat(&app, &kit, &sid, "me").unwrap_err().status, 404, "someone outside the game left it");
        assert_eq!(do_leave_seat(&app, &me, &sid, "me").unwrap_err().status, 404, "the host has no seat to give up");
        assert!(app.play.seats.holds(&sid, pat.id), "someone else's `me` freed a seat");
        assert_eq!(do_move_seat(&app, &pat, &sid, "me", &body(json!({"seat": 2}))).unwrap_err().status, 404, "a guest moved itself");
        do_leave_seat(&app, &pat, &sid, "me").unwrap();
        assert_eq!(do_get_play(&app, &pat, &sid, "", "").unwrap_err().status, 404, "watching after leaving");
        // Joining again, by the command a page runs: the app goes to the game.
        let r = witty::module::CommandRequest { params: [("code".to_string(), json!(code))].into(), ..Default::default() };
        let a = json!(crate::api::commands::run(&app, &host, &host, &pat, "room.join", &r).await.unwrap());
        assert_eq!(a["go"]["to"], format!("/game/7?join={sid}"), "{a}");

        // Rooms: a Kids profile's game can't be opened; the host's can.
        assert_eq!(
            do_play_room(&app, &who(3, "kids"), &sid, &body(json!({"open": true}))).unwrap_err().status,
            403,
            "a Kids profile opened a room"
        );
        let (s, v) = do_play_room(&app, &me, &sid, &body(json!({"open": true}))).unwrap();
        assert!(s == 200 && v["open"] == true, "opening a room: {v}");
        assert_eq!(
            do_play_join(&app, &host, &kira, &body(json!({"room": sid}))).await.unwrap_err().status,
            404,
            "a Kids profile joined an open room"
        );

        // The connection's limits.
        let old =
            crate::api::play::do_offer_stream(&app, &me, &sid, &body(json!({"hello": {"v": 1}, "sdp": "x"})), "", false).await.unwrap_err();
        assert!(old.status == 400 && old.code == "bad-hello", "an old hello: {old:?}");
        let none = crate::api::play::do_offer_stream(&app, &me, "nosuch", &body(json!({})), "", false).await.unwrap_err();
        assert!(none.status == 404 && none.code == "no-session", "no such game: {none:?}");
        for _ in 0..crate::play::peers::OFFER_BURST {
            let _ = crate::api::play::do_offer_stream(&app, &me, &sid, &body(json!({"hello": {"v": 1}})), "", false).await;
        }
        let past = crate::api::play::do_offer_stream(&app, &me, &sid, &body(json!({})), "", false).await.unwrap_err();
        assert!(past.status == 429 && past.retry_after.is_some(), "past the offers: {past:?}");

        // A screenshot kept in its memories, shown and deleted. The test core draws nothing until someone watches,
        // so with nobody connected there's no picture to keep, and it says so.
        if app.play.manager.get(&sid).unwrap().screenshot().is_err() {
            assert_eq!(do_keep_screenshot(&app, &me, &sid).unwrap_err().status, 409, "keeping a screenshot of nothing");
            assert_eq!(crate::api::play::do_play_screenshot(&app, &me, &sid).unwrap_err().status, 409, "a screenshot of nothing");
        }
        assert_eq!(do_keep_screenshot(&app, &pat, &sid).unwrap_err().status, 404, "someone who joined kept a screenshot");
        let shots = app.save_dir(3, 7).unwrap().join("shots");
        std::fs::create_dir_all(&shots).unwrap();
        let name = "1800000000000000000.png";
        std::fs::write(shots.join(name), b"\x89PNG").unwrap();
        assert_eq!(do_get_shot(&app, &host, &me, "7", name, None).await.unwrap(), b"\x89PNG");
        assert_eq!(do_get_shot(&app, &host, &pat, "7", name, None).await.unwrap_err().status, 404, "someone else's screenshot");
        assert_eq!(do_get_shot(&app, &host, &me, "7", "../x.png", None).await.unwrap_err().status, 404, "a name that isn't one");
        do_delete_shot(&app, &host, &me, "7", name).await.unwrap();

        // The server ends the game: its person's time ran out.
        let stopped = crate::lifecycle::session_stopped(&app, &json!({"session": "h1", "reason": "screen-time"}));
        assert_eq!(stopped.map(|s| s.sid), Some(sid.clone()));
        wait_for(|| app.play.manager.get(&sid).is_none()).await;
        wait_for(|| *live.0.ended.lock().unwrap() == ["h1"]).await;
        assert!(playing_now(&app, 3).is_none(), "still playing after the game ended");
        assert_eq!(do_get_play(&app, &me, &sid, "", "").unwrap_err().status, 404, "an ended game");

        // Another game, stopped by its person: the answer comes once it has saved.
        let (s, info) = play(json!({"resume": true})).await.unwrap();
        assert_eq!(s, 201, "play again: {info}");
        let id = info["id"].as_str().unwrap().to_string();
        let auto = app.save_dir(3, 7).unwrap().join("auto.state");
        let _ = std::fs::remove_file(&auto);
        assert_eq!(do_stop_play(&app, &me, &id, Some("maybe")).await.unwrap_err().status, 400, "save is true or false");
        assert_eq!(do_stop_play(&app, &me, &id, None).await.unwrap().0, 200);
        assert!(app.play.manager.get(&id).is_none(), "the game went on after stopping");
        assert!(auto.exists(), "Save and quit wrote no resume state");
        wait_for(|| live.0.ended.lock().unwrap().len() == 2).await;

        // Quit without saving: the resume state isn't written, so the last one stays as it was.
        let (s, info) = play(json!({"resume": true})).await.unwrap();
        assert_eq!(s, 201, "play a third time: {info}");
        let id = info["id"].as_str().unwrap().to_string();
        let _ = std::fs::remove_file(&auto);
        assert_eq!(do_stop_play(&app, &me, &id, Some("false")).await.unwrap().0, 200);
        assert!(app.play.manager.get(&id).is_none(), "the game went on after quitting without saving");
        assert!(!auto.exists(), "quitting without saving wrote the resume state");
        wait_for(|| live.0.ended.lock().unwrap().len() == 3).await;

        // A game from an archive: unpacked as it starts, and its space let go when it ends.
        let (s, info) = do_play_game(&app, &host, &host, &me, "8", b"{}", &req).await.unwrap();
        assert!(s == 201 && info["itemId"] == 8, "play from an archive: {info}");
        assert!(app.play.archives(&app).unwrap().used() > 0, "nothing was unpacked");
        let id = info["id"].as_str().unwrap().to_string();
        assert_eq!(do_stop_play(&app, &me, &id, None).await.unwrap().0, 200);
    }
}
