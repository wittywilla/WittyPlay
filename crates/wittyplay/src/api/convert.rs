// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Converting a library both ways, for the server's first-run setup and for administrators:
//!
//! - gather: for each game without a `.wittyplay`, what the standard files beside it say (its entry in the folder's
//!   gamelist.xml, its .nfo, pictures named after it, .rmp and .cfg files) and, if asked, what WittyPlay already knows
//!   of it, into `Game (USA).wittyplay` beside it;
//! - writeout: each game's `.wittyplay` out to those standard files.
//!
//! One conversion runs at a time, game by game, so a small machine keeps up with everything else. Only an administrator
//! can start one: it writes in the owner's games folders, which a scan never does. A game whose folder can't be written
//! to is counted as failed and the rest carry on. `retire` puts away the files that were converted, keeping what was in
//! each as `<name>.bak`: only those WittyPlay wrote, as the server lets a module touch no others.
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
use super::sidecar::{gathered, write_out_beside};
use crate::app::App;
use crate::beside::Shelf;
use crate::common::read_json;
use crate::sidecar::{ConvertGame, identity_for, library_doc, module_version, verdict_of};
use crate::tasks::Task;
use crate::web::{Done, Fail, Who, done, first};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use witty::host::HostClient;
use witty::web::{Query, Response, Router, State, get};
use witty::{Cx, Problem};
use wittyplay_core::consoles::TEST_CONSOLE;
use wittyplay_file::{About, Details, Verdict};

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
    let mut sql = "SELECT item_id, console, title FROM wittyplay_game_details WHERE path <> '' AND console <> ?".to_string();
    let mut args: Vec<rusqlite::types::Value> = vec![TEST_CONSOLE.to_string().into()];
    if library > 0 {
        sql.push_str(" AND library_id = ?");
        args.push(library.into());
    }
    sql.push_str(" ORDER BY item_id");
    let fail = |e: rusqlite::Error| Fail::failed("WittyPlay can't read its games", e);
    let mut st = c.prepare(&sql).map_err(fail)?;
    let rows = st
        .query_map(rusqlite::params_from_iter(args), |r| Ok(ConvertGame { id: r.get(0)?, console: r.get(1)?, title: r.get(2)? }))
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

/// Counts the games of one library (0: all) by what the last scan found beside them.
pub fn count_convert(app: &App, library: i64) -> Result<Counts, Fail> {
    let db = app.db()?;
    let c = db.lock();
    c.query_row(
        "SELECT COUNT(*), TOTAL(b.wittyplay), TOTAL(b.standard), TOTAL(b.standard AND NOT b.wittyplay) FROM wittyplay_game_details d
         LEFT JOIN wittyplay_beside_has b ON b.item_id = d.item_id WHERE d.path <> '' AND d.console <> ? AND (? <= 0 OR d.library_id = ?)",
        rusqlite::params![TEST_CONSOLE, library, library],
        |r| {
            let n = |i| r.get::<_, f64>(i).map(|n| n as usize);
            Ok(Counts { games: r.get::<_, i64>(0)? as usize, with: n(1)?, standard: n(2)?, gather: n(3)? })
        },
    )
    .map_err(|e| Fail::failed("WittyPlay can't read its games", e))
}

/// GET /games/wittyplay/convert[?library=]: the counts, and the conversion running or last run.
pub async fn do_counts(app: &Arc<App>, who: &Who, q: &[(String, String)]) -> Done {
    who.admin_only()?;
    let library = first(q, "library").and_then(|l| l.parse::<i64>().ok()).unwrap_or(0);
    let n = count_convert(app, library)?;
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
pub async fn do_start(app: &Arc<App>, host: &HostClient, who: &Who, body: &[u8]) -> Done {
    who.admin_only()?;
    let b: StartBody = read_json(body, 4 << 10, "this request can't be read")?;
    if b.direction != DIRECTION_GATHER && b.direction != DIRECTION_WRITEOUT {
        return Err(Fail::bad(r#"direction is "gather" or "writeout""#));
    }
    let source = if b.source.is_empty() { SOURCE_FILES.to_string() } else { b.source };
    if source != SOURCE_FILES && source != SOURCE_LIBRARY {
        return Err(Fail::bad(r#"source is "files" or "library""#));
    }
    let o = ConvertOptions { direction: b.direction, source, overwrite: b.overwrite, retire: false, library: b.library };
    start_conversion(app, host, o).await?;
    Ok((202, json!(app.convert.snapshot())))
}

/// Starts a conversion in the background, and says the id of its row in the server's Tasks ("" when the server made
/// none). The row's cancel button stops it as `DELETE /games/wittyplay/convert` does.
pub async fn start_conversion(app: &Arc<App>, host: &HostClient, o: ConvertOptions) -> Result<String, Fail> {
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
    let title =
        if o.direction == DIRECTION_GATHER { "Gathering game files into .wittyplay" } else { "Writing .wittyplay out to game files" };
    let task = app.tasks.start(host, title, token.clone()).await;
    let id = task.id.clone();
    let (me, host) = (app.clone(), host.clone());
    tokio::spawn(async move { run_conversion(me, host, task, token, games, o).await });
    Ok(id)
}

/// GET /convert/counts: the server's conversion screen's games row. `withMetadata`: games with standard files beside them
/// (a gamelist.xml entry, an NFO, box art or screenshots, a remap or an input override); `withInfo`: games with a
/// `.wittyplay` beside them.
pub async fn do_setup_counts(app: &Arc<App>, who: &Who) -> Done {
    who.admin_only()?;
    let n = count_convert(app, 0)?;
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
/// conversion's row in the server's Tasks.
pub async fn do_setup_start(app: &Arc<App>, host: &HostClient, who: &Who, body: &[u8]) -> Done {
    who.admin_only()?;
    let b: SetupBody = read_json(body, 4 << 10, "this request can't be read")?;
    let direction = match b.direction.as_str() {
        "gather" => DIRECTION_GATHER,
        "spread" => DIRECTION_WRITEOUT,
        _ => return Err(Fail::bad(r#"direction is "gather" or "spread""#)),
    };
    let task = start_conversion(
        app,
        host,
        ConvertOptions { direction: direction.into(), source: SOURCE_FILES.into(), retire: b.retire, ..Default::default() },
    )
    .await?;
    Ok((202, json!({"task": task})))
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

/// Goes through the games one at a time.
async fn run_conversion(app: Arc<App>, host: HostClient, task: Task, token: CancellationToken, games: Vec<ConvertGame>, o: ConvertOptions) {
    let c = &app.convert;
    let mut stay = 0;
    let total = games.len();
    for (i, g) in games.into_iter().enumerate() {
        if token.is_cancelled() {
            task.done(&format!("Stopped after {i} of {total} games. What was written stays.")).await;
            c.update(|s| (s.state, s.finished) = ("stopped".into(), now()));
            return;
        }
        task.progress(i, total, "Games").await;
        let result = if o.direction == DIRECTION_GATHER {
            gather_game(&app, &host, &g, &o.source, o.overwrite, o.retire).await
        } else {
            write_out_game(&app, &host, &g, o.overwrite, o.retire).await
        };
        if let Ok(done) = &result {
            stay += done.stay;
        }
        c.update(|s| {
            s.done += 1;
            match &result {
                Err(e) => {
                    s.failed += 1;
                    if s.errors.len() < MAX_ERRORS {
                        s.errors.push(ConvertError { item: g.id, title: g.title.clone(), error: e.clone() });
                    }
                }
                Ok(done) if done.written => s.written += 1,
                Ok(_) => s.skipped += 1,
            }
        });
    }
    let n = c.snapshot();
    let mut words = format!("Wrote files for {} of {total} games.", n.written);
    if n.failed > 0 {
        words.push_str(&format!(" {} couldn't be done.", n.failed));
    }
    if stay > 0 {
        words.push_str(&format!(" Converted files WittyPlay didn't write stay where they are: {stay}."));
    }
    if n.failed > 0 && n.failed == total {
        task.failed(&words).await;
    } else {
        task.done(&words).await;
    }
    c.update(|s| (s.state, s.finished) = ("done".into(), now()));
    tracing::info!(cat = "games", direction = o.direction.as_str(), status = ?c.snapshot(), "a conversion finished");
}

/// What converting one game did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Converted {
    /// Files were written.
    pub written: bool,
    /// How many converted files were to be put away and aren't WittyPlay's to move.
    pub stay: usize,
}

/// Writes a game's `.wittyplay` from what is beside it (and, for source `library`, what WittyPlay knows). Nothing
/// written and no error: there was nothing to write, or one is there already.
pub async fn gather_game(
    app: &App,
    host: &HostClient,
    g: &ConvertGame,
    source: &str,
    overwrite: bool,
    retire: bool,
) -> Result<Converted, String> {
    let mut shelf = Shelf::get(app, host, g.id).await?;
    let mut out = Converted::default();
    if !overwrite && shelf.beside().wittyplay.is_some() {
        return Ok(out);
    }
    let (d, found) = gathered(host, &shelf).await.map_err(|e| e.to_string())?;
    let d = if source == SOURCE_LIBRARY { Some(library_doc(app, g, d)) } else { d };
    let Some(mut d) = d else { return Ok(out) };
    let game = d.game.get_or_insert_with(About::default);
    let details = game.details.get_or_insert_with(Details::default);
    if details.console.is_empty() {
        details.console = g.console.clone();
    }
    if game.identity.as_ref().is_none_or(|i| i.size == 0) {
        game.identity = Some(identity_for(app, host, &shelf, game.identity.as_ref()).await);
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
    let name = shelf.sidecar_name();
    shelf.write(app, host, &name, b).await?;
    out.written = true;
    if retire {
        for name in &found.sources {
            out.stay += usize::from(!shelf.retire(app, host, name).await?);
        }
    }
    Ok(out)
}

/// Writes a game's `.wittyplay` out to the standard files beside it.
pub async fn write_out_game(app: &App, host: &HostClient, g: &ConvertGame, overwrite: bool, retire: bool) -> Result<Converted, String> {
    let mut shelf = Shelf::get(app, host, g.id).await?;
    let mut out = Converted::default();
    let Some(read) = shelf.sidecar(host).await else { return Ok(out) };
    let d = read.map_err(|e| e.to_string())?;
    if d.game.is_none() && d.controls.is_none() {
        return Ok(out);
    }
    if verdict_of(app, host, &d, &shelf).await == Verdict::Other {
        return Err("its .wittyplay was made for another dump of this game: not written out".into());
    }
    let did = write_out_beside(app, host, &mut shelf, &d, &g.console, overwrite).await?;
    out.written = !did.files.is_empty();
    if retire && did.problem.is_empty() {
        let name = shelf.sidecar_name();
        out.stay = usize::from(!shelf.retire(app, host, &name).await?);
    }
    Ok(out)
}

async fn counts(State(app): AppState, cx: Cx, Query(q): Query<Vec<(String, String)>>) -> Result<Response, Problem> {
    Ok(done(do_counts(&app, &Who::of(&app, &cx)?, &q).await))
}
async fn start(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_start(&app, cx.host_as_module(), &Who::of(&app, &cx)?, &body).await))
}
async fn stop(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_stop(&app, &Who::of(&app, &cx)?)))
}
async fn status(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_status(&app, &Who::of(&app, &cx)?)))
}
async fn setup_counts(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Ok(done(do_setup_counts(&app, &Who::of(&app, &cx)?).await))
}
async fn setup_start(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_setup_start(&app, cx.host_as_module(), &Who::of(&app, &cx)?, &body).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::kit::{Fixture, png};
    use witty::host::TaskPatchState;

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
        f.game(7, "Made Up Quest (USA).sfc");
        f.game(8, "Lonely (USA).sfc");
        let dir = f.games.path();
        let list = br#"<gameList><game><path>./Made Up Quest (USA).sfc</path><name>Made Up Quest</name><desc>Gathered.</desc><genre>Puzzle</genre></game></gameList>"#;
        crate::beside::keep_gamelist(&f.app, 1, "", "", list).unwrap(); // as a scan does
        std::fs::write(dir.join("Made Up Quest (USA)-boxart.png"), png()).unwrap();
        f.look(7);

        assert_eq!(do_counts(&f.app, &viewer(), &[]).await.unwrap_err().status, 403, "a viewer saw the conversion");
        let (status, c) = ok(do_counts(&f.app, &admin(), &[]).await);
        assert_eq!(status, 200);
        assert_eq!(
            (&c["games"], &c["toGather"], &c["toGatherLibrary"], &c["withWittyplay"]),
            (&json!(2), &json!(1), &json!(2), &json!(0)),
            "{c}"
        );
        assert_eq!(do_start(&f.app, &f.host, &admin(), br#"{"direction":"sideways"}"#).await.unwrap_err().status, 400, "a bad direction");
        assert_eq!(
            do_start(&f.app, &f.host, &admin(), br#"{"direction":"gather","source":"sideways"}"#).await.unwrap_err().status,
            400,
            "a bad source"
        );
        assert_eq!(ok(do_start(&f.app, &f.host, &admin(), br#"{"direction":"gather"}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.total, s.written, s.skipped, s.failed), ("done", 2, 1, 1, 0), "{s:?}");
        let d = f.shelf(7).sidecar(&f.host).await.unwrap().unwrap();
        let game = d.game.as_ref().unwrap();
        assert_eq!(game.details.as_ref().unwrap().title, "Made Up Quest");
        assert_eq!(game.details.as_ref().unwrap().console, "snes");
        assert!(!game.artwork.first("boxfront").is_empty());
        assert!(!game.identity.as_ref().unwrap().sha1.is_empty());
        assert_eq!(d.authorship.as_ref().unwrap().tool.as_ref().unwrap().name, "WittyPlay");
        assert_eq!(verdict_of(&f.app, &f.host, &d, &f.shelf(7)).await, Verdict::Same);

        // Write out: into a folder with nothing beside the game but its .wittyplay.
        std::fs::remove_file(dir.join("Made Up Quest (USA)-boxart.png")).unwrap();
        assert_eq!(ok(do_start(&f.app, &f.host, &admin(), br#"{"direction":"writeout"}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.written), ("done", 1), "{s:?}");
        let gl = std::fs::read_to_string(dir.join("gamelist.xml")).unwrap();
        assert!(gl.contains("<desc>Gathered.</desc>"), "gamelist.xml:\n{gl}");
        assert!(dir.join("Made Up Quest (USA)-boxart.png").exists(), "box art wasn't written out");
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
        f.look(7);

        assert_eq!(do_setup_counts(&f.app, &viewer()).await.unwrap_err().status, 403, "a viewer");
        assert_eq!(ok(do_setup_counts(&f.app, &admin()).await).1, json!({"games": 2, "withInfo": 0, "withMetadata": 1}));
        assert_eq!(
            do_setup_start(&f.app, &f.host, &admin(), br#"{"direction":"sideways"}"#).await.unwrap_err().status,
            400,
            "a bad direction"
        );
        let (status, started) =
            ok(do_setup_start(&f.app, &f.host, &admin(), br#"{"direction":"gather","retire":true,"subtitles":true}"#).await);
        assert_eq!(status, 202);
        assert_eq!(started, json!({"task": "t1"}));
        let s = f.app.convert.settled().await;
        assert_eq!(
            f.fake.tasks.ended(0),
            (
                Some(TaskPatchState::Done),
                "Wrote files for 1 of 2 games. Converted files WittyPlay didn't write stay where they are: 1.".into()
            )
        );
        assert_eq!((s.state.as_str(), s.written, s.skipped), ("done", 1, 1), "{s:?}");
        assert!(nfo.exists(), "a person's own NFO was taken away");
        assert_eq!(ok(do_setup_counts(&f.app, &admin()).await).1, json!({"games": 2, "withInfo": 1, "withMetadata": 1}));

        // Spread: the .wittyplay out to an NFO, and the .wittyplay, which is WittyPlay's own, kept as .bak.
        std::fs::remove_file(&nfo).unwrap();
        assert_eq!(ok(do_setup_start(&f.app, &f.host, &admin(), br#"{"direction":"spread","retire":true}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.written), ("done", 1), "{s:?}");
        let b = std::fs::read_to_string(&nfo).unwrap();
        assert!(b.contains("From the NFO."), "written out: {b}");
        assert!(f.games.path().join("Made Up Quest (USA).wittyplay.bak").exists(), "the .wittyplay was not kept as .bak");
        assert!(!f.games.path().join("Made Up Quest (USA).wittyplay").exists(), "the .wittyplay is still there");
        assert_eq!(ok(do_setup_counts(&f.app, &admin()).await).1, json!({"games": 2, "withInfo": 0, "withMetadata": 1}));
    }

    /// A conversion runs one at a time and a stop ends it after the game it is on (Go's stop and 409).
    #[tokio::test]
    async fn one_conversion_at_a_time_and_a_stop() {
        let f = Fixture::new().await;
        for i in 1..=3 {
            f.game(i, &format!("Game {i} (USA).sfc"));
        }
        assert_eq!(ok(do_start(&f.app, &f.host, &admin(), br#"{"direction":"gather","source":"library"}"#).await).0, 202);
        // No await has let it run yet: it is running, so another is refused, and a stop is heard.
        assert_eq!(do_start(&f.app, &f.host, &admin(), br#"{"direction":"gather"}"#).await.unwrap_err().status, 409);
        f.app.tasks.on_cancelled(&json!({"id": "t1"})); // the button of its row in Tasks
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.total, s.done), ("stopped", 3, 0), "{s:?}");
        assert!(f.fake.tasks.ended(0).1.starts_with("Stopped after 0 of 3 games"));
        assert!(!f.games.path().join("Game 1 (USA).wittyplay").exists(), "nothing was written after the stop");
        // Then another may start, and a library's games go through it with what WittyPlay knows of them.
        assert_eq!(ok(do_start(&f.app, &f.host, &admin(), br#"{"direction":"gather","source":"library"}"#).await).0, 202);
        let s = f.app.convert.settled().await;
        assert_eq!((s.state.as_str(), s.written, s.failed), ("done", 3, 0), "{s:?}");
        let d = f.shelf(1).sidecar(&f.host).await.unwrap().unwrap();
        assert_eq!(d.game.unwrap().details.unwrap().title, "Game 1 (USA)");
    }
}
