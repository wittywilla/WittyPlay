// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Converting a library both ways, for the server's first-run setup and for administrators (Go's
//! api/wittyplay_convert.go):
//!
//! - gather: for each game without a `.wittyplay`, what the standard files beside it say (a folder's gamelist.xml, its
//!   .nfo, pictures in media/ folders or named after it, .rmp and .cfg files) and, if asked, what WittyPlay already knows
//!   of it, into `Game (USA).wittyplay` beside it;
//! - writeout: each game's `.wittyplay` out to those standard files.
//!
//! One conversion runs at a time, game by game, so a small machine keeps up with everything else. Only an administrator
//! can start one: it writes in the owner's games folders, which a scan never does. A game whose folder can't be written
//! to is counted as failed and the rest carry on. `retire` renames the files a game's `.wittyplay` was gathered from (or,
//! spreading, the `.wittyplay` once written out) to `<name>.bak`: nothing is deleted.
//!
//! | route | |
//! |---|---|
//! | `GET /games/wittyplay/convert` | counts, and the conversion running or last run |
//! | `POST /games/wittyplay/convert` | start: `{direction, source, overwrite, library}` |
//! | `GET /games/wittyplay/convert/status` | the conversion's progress |
//! | `DELETE /games/wittyplay/convert` | stop it after the game it is on |
//! | `GET /convert/counts` | the server's conversion screen's games row: `{games, withMetadata, withInfo}` |
//! | `POST /convert` | `{direction: gather\|spread, retire, subtitles}`: 202 `{task}` |

use super::AppState;
use crate::app::App;
use crate::common::read_json;
use crate::sidecar::{
    ConvertGame, find_sidecar, game_facts, identity_for, library_doc, module_version, read_sidecar, retire_file, write_sidecar_file,
};
use crate::web::{Done, Fail, Who, done, first};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use witty::web::{Query, Response, Router, State, get};
use witty::{Cx, Problem};
use wittyplay_core::consoles::TEST_CONSOLE;
use wittyplay_file::{About, Details, Verdict, compare};
use wittyplay_gamefiles::{Options, gather, has, sidecar_path, write_out};

/// Only the standard files beside a game.
pub const SOURCE_FILES: &str = "files";
/// And what WittyPlay knows of it.
pub const SOURCE_LIBRARY: &str = "library";
/// Standard files into `.wittyplay` files.
pub const DIRECTION_GATHER: &str = "gather";
/// `.wittyplay` files out to the standard files.
pub const DIRECTION_WRITEOUT: &str = "writeout";
/// The most errors a conversion keeps.
pub const MAX_ERRORS: usize = 20;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/wittyplay/convert", get(counts).post(start).delete(stop))
        .route("/games/wittyplay/convert/status", get(status))
        .route("/convert/counts", get(setup_counts))
        .route("/convert", witty::web::post(setup_start))
}

/// One game a conversion could not do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ConvertError {
    /// The game.
    pub item: i64,
    /// Its title.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// What went wrong.
    pub error: String,
}

/// A conversion's progress.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ConvertStatus {
    /// `idle`, `running`, `done`, `stopped` or `failed`.
    pub state: String,
    /// `gather` or `writeout`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub direction: String,
    /// `files` or `library`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// How many games.
    pub total: usize,
    /// How many are done.
    pub done: usize,
    /// How many got files written.
    pub written: usize,
    /// How many had nothing to do.
    pub skipped: usize,
    /// How many failed.
    pub failed: usize,
    /// The first 20.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ConvertError>,
    /// When it started, in Unix seconds.
    #[serde(skip_serializing_if = "is_zero")]
    pub started: i64,
    /// When it finished, in Unix seconds.
    #[serde(skip_serializing_if = "is_zero")]
    pub finished: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// What the one conversion at a time is doing.
pub struct Converter {
    status: Mutex<ConvertStatus>,
    cancel: Mutex<Option<CancellationToken>>,
    state: watch::Sender<String>,
}

impl Default for Converter {
    fn default() -> Self {
        let status = ConvertStatus { state: "idle".into(), ..Default::default() };
        Converter { state: watch::channel(status.state.clone()).0, status: Mutex::new(status), cancel: Mutex::new(None) }
    }
}

impl Converter {
    /// The progress now.
    pub fn snapshot(&self) -> ConvertStatus {
        self.status.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn update(&self, f: impl FnOnce(&mut ConvertStatus)) {
        let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut s);
        self.state.send_replace(s.state.clone());
    }

    /// Waits until no conversion is running, and gives its progress.
    #[cfg(test)]
    pub async fn settled(&self) -> ConvertStatus {
        let mut rx = self.state.subscribe();
        let _ = rx.wait_for(|s| s != "running").await;
        self.snapshot()
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The games a conversion may go through: every game with a file, in one library or all.
pub fn convert_games(app: &App, library: i64) -> Result<Vec<ConvertGame>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut sql =
        "SELECT item_id, library_id, console, title, path FROM wittyplay_game_details WHERE path <> '' AND console <> ?".to_string();
    let mut args: Vec<rusqlite::types::Value> = vec![TEST_CONSOLE.to_string().into()];
    if library > 0 {
        sql.push_str(" AND library_id = ?");
        args.push(library.into());
    }
    sql.push_str(" ORDER BY item_id");
    let fail = |e: rusqlite::Error| Fail::failed("WittyPlay can't read its games", e);
    let mut st = c.prepare(&sql).map_err(fail)?;
    let rows = st
        .query_map(rusqlite::params_from_iter(args), |r| {
            Ok(ConvertGame { id: r.get(0)?, library: r.get(1)?, console: r.get(2)?, title: r.get(3)?, path: r.get::<_, String>(4)?.into() })
        })
        .map_err(fail)?;
    rows.collect::<Result<Vec<ConvertGame>, rusqlite::Error>>().map_err(fail)
}

/// How many games there are, how many have a `.wittyplay`, how many have standard files beside them, and what gathering
/// would go through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Every game with a file.
    pub games: usize,
    /// With a `.wittyplay`.
    pub with: usize,
    /// With standard files beside them.
    pub standard: usize,
    /// With standard files and no `.wittyplay`.
    pub gather: usize,
}

/// Counts the games of one library (0: all) by what is beside them.
pub fn count_convert(app: &App, library: i64) -> Result<Counts, Fail> {
    let games = convert_games(app, library)?;
    let mut c = Counts { games: games.len(), ..Default::default() };
    for g in &games {
        let have = find_sidecar(&g.path).is_some();
        let std = has(&g.path);
        c.with += usize::from(have);
        c.standard += usize::from(std);
        c.gather += usize::from(std && !have);
    }
    Ok(c)
}

/// Runs `f` where it may block, away from the routes.
async fn blocking<T: Send + 'static>(app: &Arc<App>, f: impl FnOnce(&App) -> T + Send + 'static) -> Result<T, Fail> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || f(&app)).await.map_err(|e| Fail::failed("the count was stopped", e))
}

/// GET /games/wittyplay/convert[?library=]: the counts, and the conversion running or last run.
pub async fn do_counts(app: &Arc<App>, who: &Who, q: &[(String, String)]) -> Done {
    who.admin_only()?;
    let library = first(q, "library").and_then(|l| l.parse::<i64>().ok()).unwrap_or(0);
    let n = blocking(app, move |a| count_convert(a, library)).await??;
    let flagged: i64 = app
        .db()?
        .lock()
        .query_row("SELECT COUNT(*) FROM wittyplay_sidecars WHERE verdict = ?", [Verdict::Other.as_str()], |r| r.get(0))
        .unwrap_or(0);
    Ok((
        200,
        json!({
            "games": n.games,
            "withWittyplay": n.with,
            "withStandard": n.standard,
            // What each direction goes through: gather from files only, gather with the library's own knowledge too
            // (every game without one), and write out.
            "toGather": n.gather,
            "toGatherLibrary": n.games - n.with,
            "toWriteOut": n.with,
            "flagged": flagged,
            "status": app.convert.snapshot(),
        }),
    ))
}

/// What a conversion does.
#[derive(Debug, Clone, Default)]
pub struct ConvertOptions {
    /// `gather` or `writeout`.
    pub direction: String,
    /// `files` or `library`.
    pub source: String,
    /// Replaces what is there.
    pub overwrite: bool,
    /// Keeps what was converted as `.bak`.
    pub retire: bool,
    /// One library, or 0 for all.
    pub library: i64,
}

/// What `POST /games/wittyplay/convert` takes.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct StartBody {
    direction: String,
    source: String,
    overwrite: bool,
    library: i64,
}

/// POST /games/wittyplay/convert {direction, source, overwrite, library}: starts a conversion, and answers 202 with its
/// status. 409 when one is running.
pub async fn do_start(app: &Arc<App>, who: &Who, body: &[u8]) -> Done {
    who.admin_only()?;
    let b: StartBody = read_json(body, 4 << 10, "this request can't be read")?;
    if b.direction != DIRECTION_GATHER && b.direction != DIRECTION_WRITEOUT {
        return Err(Fail::bad(r#"direction is "gather" or "writeout""#));
    }
    let source = if b.source.is_empty() { SOURCE_FILES.to_string() } else { b.source };
    if source != SOURCE_FILES && source != SOURCE_LIBRARY {
        return Err(Fail::bad(r#"source is "files" or "library""#));
    }
    start_conversion(app, ConvertOptions { direction: b.direction, source, overwrite: b.overwrite, retire: false, library: b.library })?;
    Ok((202, json!(app.convert.snapshot())))
}

/// Starts a conversion in the background, and says the key the server's task of it would have.
pub fn start_conversion(app: &Arc<App>, o: ConvertOptions) -> Result<String, Fail> {
    let games = convert_games(app, o.library)?;
    let token = CancellationToken::new();
    {
        let c = &app.convert;
        let mut s = c.status.lock().unwrap_or_else(PoisonError::into_inner);
        if s.state == "running" {
            return Err(Fail::new(409, "PLAY409", "a conversion is running already"));
        }
        *c.cancel.lock().unwrap_or_else(PoisonError::into_inner) = Some(token.clone());
        *s = ConvertStatus {
            state: "running".into(),
            direction: o.direction.clone(),
            source: o.source.clone(),
            total: games.len(),
            started: now(),
            ..Default::default()
        };
        c.state.send_replace(s.state.clone());
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let task = format!("wittyplay-convert-{nanos}");
    let me = app.clone();
    tokio::spawn(async move { run_conversion(me, token, games, o).await });
    Ok(format!("wittyplay/{task}"))
}

/// GET /convert/counts: the server's conversion screen's games row. `withMetadata`: games with standard files beside them
/// (a gamelist.xml entry, an NFO, box art or screenshots, a remap or an input override); `withInfo`: games with a
/// `.wittyplay` beside them.
pub async fn do_setup_counts(app: &Arc<App>, who: &Who) -> Done {
    who.admin_only()?;
    let n = blocking(app, |a| count_convert(a, 0)).await??;
    Ok((200, json!({"games": n.games, "withMetadata": n.standard, "withInfo": n.with})))
}

/// What `POST /convert` takes.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SetupBody {
    direction: String,
    retire: bool,
}

/// POST /convert {direction: gather|spread, retire, subtitles}: gather is the standard files into `.wittyplay` files,
/// spread is `.wittyplay` files out to the standard ones. `subtitles` means nothing for games. 202 `{task}`: the
/// key of the conversion, `wittyplay/<name>`.
pub async fn do_setup_start(app: &Arc<App>, who: &Who, body: &[u8]) -> Done {
    who.admin_only()?;
    let b: SetupBody = read_json(body, 4 << 10, "this request can't be read")?;
    let direction = match b.direction.as_str() {
        "gather" => DIRECTION_GATHER,
        "spread" => DIRECTION_WRITEOUT,
        _ => return Err(Fail::bad(r#"direction is "gather" or "spread""#)),
    };
    let key = start_conversion(
        app,
        ConvertOptions { direction: direction.into(), source: SOURCE_FILES.into(), retire: b.retire, ..Default::default() },
    )?;
    Ok((202, json!({"task": key})))
}

/// GET /games/wittyplay/convert/status: the conversion's progress.
pub fn do_status(app: &App, who: &Who) -> Done {
    who.admin_only()?;
    Ok((200, json!(app.convert.snapshot())))
}

/// DELETE /games/wittyplay/convert: stops the conversion after the game it is on.
pub fn do_stop(app: &App, who: &Who) -> Done {
    who.admin_only()?;
    if let Some(t) = &*app.convert.cancel.lock().unwrap_or_else(PoisonError::into_inner) {
        t.cancel();
    }
    Ok((200, json!(app.convert.snapshot())))
}

/// Goes through the games one at a time, off the runtime's threads.
async fn run_conversion(app: Arc<App>, token: CancellationToken, games: Vec<ConvertGame>, o: ConvertOptions) {
    let c = &app.convert;
    let o = Arc::new(o);
    for g in games {
        if token.is_cancelled() {
            c.update(|s| (s.state, s.finished) = ("stopped".into(), now()));
            return;
        }
        let (a, og, gg) = (app.clone(), o.clone(), g.clone());
        let step = tokio::task::spawn_blocking(move || {
            if og.direction == DIRECTION_GATHER {
                gather_game(&a, &gg, &og.source, og.overwrite, og.retire)
            } else {
                write_out_game(&a, &gg, og.overwrite, og.retire)
            }
        })
        .await;
        let result = match step {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(cat = "games", err = %e, "the conversion stopped");
                c.update(|s| (s.state, s.finished) = ("failed".into(), now()));
                return;
            }
        };
        c.update(|s| {
            s.done += 1;
            match &result {
                Err(e) => {
                    s.failed += 1;
                    if s.errors.len() < MAX_ERRORS {
                        s.errors.push(ConvertError { item: g.id, title: g.title.clone(), error: e.clone() });
                    }
                }
                Ok(true) => s.written += 1,
                Ok(false) => s.skipped += 1,
            }
        });
    }
    c.update(|s| (s.state, s.finished) = ("done".into(), now()));
    tracing::info!(cat = "games", direction = o.direction.as_str(), status = ?c.snapshot(), "a conversion finished");
}

/// Writes a game's `.wittyplay` from what is beside it (and, for source `library`, what WittyPlay knows). False and no
/// error: nothing to write, or one is there already.
pub fn gather_game(app: &App, g: &ConvertGame, source: &str, overwrite: bool, retire: bool) -> Result<bool, String> {
    if !overwrite && find_sidecar(&g.path).is_some() {
        return Ok(false);
    }
    if std::fs::metadata(&g.path).is_err() {
        return Err("the game's file can't be found".into());
    }
    let (d, found) = gather(&g.path).map_err(|e| e.to_string())?;
    let d = if source == SOURCE_LIBRARY { Some(library_doc(app, g, d)) } else { d };
    let Some(mut d) = d else { return Ok(false) };
    let game = d.game.get_or_insert_with(About::default);
    let details = game.details.get_or_insert_with(Details::default);
    if details.console.is_empty() {
        details.console = g.console.clone();
    }
    if game.identity.as_ref().is_none_or(|i| i.size == 0) {
        game.identity = Some(identity_for(app, g, game.identity.as_ref()));
    }
    d.stamp("", "WittyPlay", module_version(), SystemTime::now());
    if let Some(a) = d.authorship.as_mut()
        && a.source.is_empty()
    {
        a.source = if source == SOURCE_LIBRARY {
            "gathered from the files beside the game and WittyPlay's game details"
        } else {
            "gathered from the files beside the game"
        }
        .into();
    }
    let b = d.encode_any().map_err(|e| e.to_string())?;
    write_sidecar_file(&sidecar_path(&g.path), &b)?;
    if retire {
        for p in &found.sources {
            retire_file(p)?;
        }
    }
    Ok(true)
}

/// Writes a game's `.wittyplay` out to the standard files beside it.
pub fn write_out_game(app: &App, g: &ConvertGame, overwrite: bool, retire: bool) -> Result<bool, String> {
    let Some(p) = find_sidecar(&g.path) else { return Ok(false) };
    let d = read_sidecar(&p).map_err(|e| e.to_string())?;
    if let Some(game) = &d.game
        && compare(game.identity.as_ref(), &game_facts(app, g.id, &g.path, game.identity.as_ref())) == Verdict::Other
    {
        return Err("its .wittyplay was made for another dump of this game: not written out".into());
    }
    if d.game.is_none() && d.controls.is_none() {
        return Ok(false);
    }
    let out = write_out(&g.path, Some(&d), &g.console, &Options { overwrite, ..Default::default() })?;
    if retire && out.problem.is_empty() {
        retire_file(&p)?;
    }
    Ok(!out.files.is_empty())
}

async fn counts(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    Ok(done(do_counts(&app, &Who::of(&cx)?, &q).await))
}
async fn start(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_start(&app, &Who::of(&cx)?, &body).await))
}
async fn stop(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_stop(&app, &Who::of(&cx)?)))
}
async fn status(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_status(&app, &Who::of(&cx)?)))
}
async fn setup_counts(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_setup_counts(&app, &Who::of(&cx)?).await))
}
async fn setup_start(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_setup_start(&app, &Who::of(&cx)?, &body).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::kit::{Fixture, png};

    fn admin() -> Who {
        Who { id: 1, admin: true, ..Default::default() }
    }

    fn viewer() -> Who {
        Who { id: 3, ..Default::default() }
    }

    fn ok(d: Done) -> (u16, serde_json::Value) {
        d.unwrap_or_else(|e| panic!("refused: {} {}", e.status, e.message))
    }

    /// The setup's conversion: counts, gather into .wittyplay files, write them back out (Go TestConvertAPI).
    #[tokio::test]
    async fn the_convert_api() {
        let f = Fixture::new().await;
        let p = f.game(7, "Made Up Quest (USA).sfc");
        f.game(8, "Lonely (USA).sfc");
        let dir = f.games.path();
        std::fs::write(
            dir.join("gamelist.xml"),
            r#"<gameList><game><path>./Made Up Quest (USA).sfc</path><name>Made Up Quest</name><desc>Gathered.</desc><genre>Puzzle</genre></game></gameList>"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("media").join("box2dfront")).unwrap();
        std::fs::write(dir.join("media").join("box2dfront").join("Made Up Quest (USA).png"), png()).unwrap();

        assert_eq!(do_counts(&f.app, &viewer(), &[]).await.unwrap_err().status, 403, "a viewer saw the conversion");
        let (status, c) = ok(do_counts(&f.app, &admin(), &[]).await);
        assert_eq!(status, 200);
        assert_eq!(
            (&c["games"], &c["toGather"], &c["toGatherLibrary"], &c["withWittyplay"]),
            (&json!(2), &json!(1), &json!(2), &json!(0)),
            "{c}"
        );
        assert_eq!(do_start(&f.app, &admin(), br#"{"direction":"sideways"}"#).await.unwrap_err().status, 400, "a bad direction");
        assert_eq!(
            do_start(&f.app, &admin(), br#"{"direction":"gather","source":"sideways"}"#).await.unwrap_err().status,
            400,
            "a bad source"
        );
        assert_eq!(ok(do_start(&f.app, &admin(), br#"{"direction":"gather"}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.total, s.written, s.skipped, s.failed), ("done", 2, 1, 1, 0), "{s:?}");
        let d = read_sidecar(&dir.join("Made Up Quest (USA).wittyplay")).unwrap();
        let game = d.game.as_ref().unwrap();
        assert_eq!(game.details.as_ref().unwrap().title, "Made Up Quest");
        assert_eq!(game.details.as_ref().unwrap().console, "snes");
        assert!(!game.artwork.first("boxfront").is_empty());
        assert!(!game.identity.as_ref().unwrap().sha1.is_empty());
        assert_eq!(d.authorship.as_ref().unwrap().tool.as_ref().unwrap().name, "WittyPlay");
        assert_eq!(wittyplay_file::compare(game.identity.as_ref(), &game_facts(&f.app, 7, &p, game.identity.as_ref())), Verdict::Same);

        // Write out: into a folder with nothing beside the game but its .wittyplay.
        std::fs::remove_file(dir.join("gamelist.xml")).unwrap();
        std::fs::remove_dir_all(dir.join("media")).unwrap();
        assert_eq!(ok(do_start(&f.app, &admin(), br#"{"direction":"writeout"}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.written), ("done", 1), "{s:?}");
        let gl = std::fs::read_to_string(dir.join("gamelist.xml")).unwrap();
        assert!(gl.contains("<desc>Gathered.</desc>"), "gamelist.xml:\n{gl}");
        assert!(dir.join("media").join("box2dfront").join("Made Up Quest (USA).png").exists(), "box art wasn't written out");
        let (status, st) = ok(do_status(&f.app, &admin()));
        assert_eq!((status, &st["direction"]), (200, &json!("writeout")));
        assert_eq!(do_status(&f.app, &viewer()).unwrap_err().status, 403);
        assert_eq!(do_stop(&f.app, &viewer()).unwrap_err().status, 403);
    }

    /// The server's conversion screen: counts, then gather, retiring what was gathered to .bak; then spread back out (Go
    /// TestSetupConvertRoutes).
    #[tokio::test]
    async fn the_setup_convert_routes() {
        let f = Fixture::new().await;
        f.game(7, "Made Up Quest (USA).sfc");
        f.game(8, "Lonely (USA).sfc");
        let nfo = f.games.path().join("Made Up Quest (USA).nfo");
        std::fs::write(&nfo, "<game><title>Made Up Quest</title><plot>From the NFO.</plot></game>").unwrap();

        assert_eq!(do_setup_counts(&f.app, &viewer()).await.unwrap_err().status, 403, "a viewer");
        assert_eq!(ok(do_setup_counts(&f.app, &admin()).await).1, json!({"games": 2, "withInfo": 0, "withMetadata": 1}));
        assert_eq!(do_setup_start(&f.app, &admin(), br#"{"direction":"sideways"}"#).await.unwrap_err().status, 400, "a bad direction");
        let (status, started) = ok(do_setup_start(&f.app, &admin(), br#"{"direction":"gather","retire":true,"subtitles":true}"#).await);
        assert_eq!(status, 202);
        assert!(started["task"].as_str().unwrap().starts_with("wittyplay/wittyplay-convert-"), "{started}");
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.written, s.skipped), ("done", 1, 1), "{s:?}");
        assert!(!nfo.exists(), "retire leaves the NFO as .bak, not where it was");
        assert!(std::fs::symlink_metadata(format!("{}.bak", nfo.display())).is_ok(), "the NFO was not kept as .bak");
        assert_eq!(ok(do_setup_counts(&f.app, &admin()).await).1, json!({"games": 2, "withInfo": 1, "withMetadata": 0}));

        // Spread: the .wittyplay out to an NFO, and the .wittyplay kept as .bak.
        assert_eq!(ok(do_setup_start(&f.app, &admin(), br#"{"direction":"spread","retire":true}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.written), ("done", 1), "{s:?}");
        let b = std::fs::read_to_string(&nfo).unwrap();
        assert!(b.contains("From the NFO."), "written out: {b}");
        assert!(f.games.path().join("Made Up Quest (USA).wittyplay.bak").exists(), "the .wittyplay was not kept as .bak");
    }

    /// A conversion runs one at a time and a stop ends it after the game it is on (Go's stop and 409).
    #[tokio::test]
    async fn one_conversion_at_a_time_and_a_stop() {
        let f = Fixture::new().await;
        for i in 1..=3 {
            f.game(i, &format!("Game {i} (USA).sfc"));
        }
        assert_eq!(ok(do_start(&f.app, &admin(), br#"{"direction":"gather","source":"library"}"#).await).0, 202);
        // No await has let it run yet: it is running, so another is refused, and a stop is heard.
        assert_eq!(do_start(&f.app, &admin(), br#"{"direction":"gather"}"#).await.unwrap_err().status, 409);
        ok(do_stop(&f.app, &admin()));
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.total, s.done), ("stopped", 3, 0), "{s:?}");
        assert!(!f.games.path().join("Game 1 (USA).wittyplay").exists(), "nothing was written after the stop");
        // Then another may start, and a library's games go through it with what WittyPlay knows of them.
        assert_eq!(ok(do_start(&f.app, &admin(), br#"{"direction":"gather","source":"library"}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.written, s.failed), ("done", 3, 0), "{s:?}");
        let d = read_sidecar(&f.games.path().join("Game 1 (USA).wittyplay")).unwrap();
        assert_eq!(d.game.unwrap().details.unwrap().title, "Game 1 (USA)");
    }
}
