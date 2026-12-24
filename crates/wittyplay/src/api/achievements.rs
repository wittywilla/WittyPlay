// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's achievements to show with the game. Nothing is earned or
//! tracked: every achievement is shown greyed out. The game is found by a checksum of its file,
//! taken the first time someone opens it and kept in the module's cache, never during a scan.
//!
//! Badges come through this module, so a browser never contacts the service and the key never
//! leaves this machine.
//!
//! A module can't open the server's folders, so a file's bytes come from the host
//! (`read_item_file`), streamed through the checksum and never held whole. Games in archives are
//! answered "unsupported": taking a checksum of one means unpacking it, which is the server's to do.

use super::AppState;
use crate::app::App;
use crate::gameitem::{Game, path_base, visible_item};
use crate::meta_sources::{gamemeta_cache, saved_source_order, source_usable};
use crate::play::game::ROUTE_BASE;
use crate::web::{Done, Fail, done, path_int};
use bytes::{Buf, Bytes};
use futures_util::StreamExt;
use serde_json::json;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use witty::host::{HostClient, Item, ReadItemFileParams};
use witty::web::{HeaderMap, IntoResponse, Path, Response, Router, State, StatusCode, get, header};
use witty::{Cx, Problem};
use wittyplay_meta::rahash::{RA_MAX_SIZE, ra_by_name, ra_consoles, ra_hash, ra_hash_name};
use wittyplay_meta::retroachievements::{RaGame, RetroAchievements, valid_badge};
use wittyplay_meta::{Ctx, Error as MetaError, Source};

/// The key the Web API is asked with, as the server keeps it.
const KEY: &str = "retroAchievementsKey";

/// Achievement answer states.
const OK: &str = "ok";
const NO_KEY: &str = "nokey";
const UNSUPPORTED: &str = "unsupported";
const NOT_FOUND: &str = "notfound";
const ERROR: &str = "error";

/// A console's list is a few megabytes.
const LIST_TIME: Duration = Duration::from_secs(90);
/// A badge is one small picture (after the game is found).
const BADGE_TIME: Duration = Duration::from_secs(40);

/// Checksums taken at once: each streams a whole file from the host.
static HASH_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// A game's achievements at the retro achievements service, as `GET /items/{id}/achievements` says.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AchievementsAnswer {
    /// `ok`, `nokey`, `unsupported`, `notfound` or `error`.
    pub state: String,
    /// The game there.
    pub game: Option<AchievementsGame>,
    /// Its achievements.
    pub achievements: Vec<AchievementView>,
    /// Words for a person.
    pub message: String,
}

/// The game as the service knows it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AchievementsGame {
    /// Its number there.
    pub id: i64,
    /// Its title there.
    pub title: String,
    /// Its page there.
    pub url: String,
    /// All its points.
    pub points: i64,
}

/// One achievement. `badge` is this module's address for its greyed-out picture, or "".
#[derive(Debug, Clone, serde::Serialize)]
pub struct AchievementView {
    /// Its number.
    pub id: i64,
    /// Its title.
    pub title: String,
    /// What it asks.
    pub description: String,
    /// What it is worth.
    pub points: i64,
    /// Where its picture is.
    pub badge: String,
}

impl AchievementsAnswer {
    /// An answer that has no game: a state and its words.
    pub fn without_game(state: &str, message: &str) -> Self {
        Self { state: state.into(), game: None, achievements: vec![], message: message.into() }
    }
}

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/items/{id}/achievements", get(list)).route("/items/{id}/achievements/badge/{badge}", get(badge))
}

fn game_id(s: &str) -> Result<i64, Fail> {
    path_int(s, "id").map_err(|_| Fail::not_found("not found"))
}

fn no_key() -> AchievementsAnswer {
    AchievementsAnswer::without_game(
        NO_KEY,
        "To see this game's achievements, an administrator can add a RetroAchievements Web API key in WittyPlay's settings, Game details.",
    )
}

/// Files of disc games, whose checksums aren't taken here.
fn is_disc(file: &str) -> bool {
    const DISC: [&str; 14] =
        [".cue", ".m3u", ".gdi", ".chd", ".ccd", ".iso", ".toc", ".cdi", ".pbp", ".cso", ".img", ".mds", ".mdf", ".nrg"];
    let name = path_base(file).to_lowercase();
    name.rfind('.').is_some_and(|i| DISC.contains(&&name[i..]))
}

/// What the service said that is wrong, in words for a person.
fn error_answer(e: &MetaError) -> AchievementsAnswer {
    match e {
        MetaError::NotFound => AchievementsAnswer::without_game(
            NOT_FOUND,
            "RetroAchievements doesn't know this exact copy of the game, or has no achievements for it.",
        ),
        MetaError::NotSet => no_key(),
        MetaError::Key => AchievementsAnswer::without_game(
            ERROR,
            "RetroAchievements didn't accept the Web API key. An administrator can check it in WittyPlay's settings, Game details.",
        ),
        MetaError::RateLimited(_) => {
            AchievementsAnswer::without_game(ERROR, "RetroAchievements asked for a pause. Try again in a few minutes.")
        }
        MetaError::Canceled | MetaError::DeadlineExceeded => {
            AchievementsAnswer::without_game(ERROR, "RetroAchievements didn't answer in time. Try again in a moment.")
        }
        _ => AchievementsAnswer::without_game(ERROR, "RetroAchievements couldn't be asked just now. Try again later."),
    }
}

/// A file's checksum, kept with the size the file had when it was taken.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    path: String,
    size: i64,
    hash: String,
}

/// Why no checksum was taken.
enum NoHash {
    /// Not taken for this file (an archive, too large, a disc, a console it isn't taken for).
    NotCovered,
    /// The file couldn't be read.
    Unreadable(String),
}

/// A host file's body as something to read from: the thread that reads waits for each chunk.
struct BodyReader {
    rt: tokio::runtime::Handle,
    body: std::pin::Pin<Box<dyn futures_util::Stream<Item = io::Result<Bytes>> + Send>>,
    chunk: Bytes,
}

impl Read for BodyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.chunk.is_empty() {
            match self.rt.block_on(self.body.next()) {
                Some(Ok(b)) => self.chunk = b,
                Some(Err(e)) => return Err(e),
                None => return Ok(0),
            }
        }
        let n = buf.len().min(self.chunk.len());
        buf[..n].copy_from_slice(&self.chunk[..n]);
        self.chunk.advance(n);
        Ok(n)
    }
}

fn hash_file(app: &App, item: i64) -> PathBuf {
    gamemeta_cache(app).join("retroachievements").join("hashes").join(format!("{item}.json"))
}

fn keep_hash(p: &std::path::Path, k: &Kept) {
    let Ok(b) = serde_json::to_vec(k) else { return };
    let Some(dir) = p.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = dir.join(format!(".hash-{}.tmp", std::process::id()));
    if std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, p).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The checksum the service knows this game's file by. It's taken once and kept in the module's cache,
/// until the file's size changes.
async fn hash_of(app: &App, host: &HostClient, it: &Item, game: &Game) -> Result<String, NoHash> {
    let path = game.path();
    if ra_by_name(&game.console) {
        return Ok(ra_hash_name(path));
    }
    let Some(file) = it.files.iter().find(|f| f.path == path) else { return Err(NoHash::NotCovered) };
    if wittyplay_archive::is_archive(path_base(path)) || file.size > RA_MAX_SIZE || file.size < 0 {
        return Err(NoHash::NotCovered);
    }
    let kept_at = hash_file(app, game.id);
    if let Some(k) = std::fs::read(&kept_at).ok().and_then(|b| serde_json::from_slice::<Kept>(&b).ok())
        && k.path == path
        && k.size == file.size
        && !k.hash.is_empty()
    {
        return Ok(k.hash);
    }
    let _slot = HASH_SLOTS.acquire().await.map_err(|e| NoHash::Unreadable(e.to_string()))?;
    let res = host
        .read_item_file(&it.id, file.index, &ReadItemFileParams { path: Some(file.path.clone()), range: None }, HeaderMap::new())
        .await
        .map_err(|e| NoHash::Unreadable(e.to_string()))?;
    let reader = BodyReader {
        rt: tokio::runtime::Handle::current(),
        body: Box::pin(res.into_body().into_data_stream().map(|r| r.map_err(io::Error::other))),
        chunk: Bytes::new(),
    };
    let (console, size) = (game.console.clone(), file.size);
    let hash = tokio::task::spawn_blocking(move || ra_hash(&console, &mut reader.take(size as u64), size))
        .await
        .map_err(|e| NoHash::Unreadable(e.to_string()))?
        .map_err(|e| match e {
            MetaError::RaNotCovered => NoHash::NotCovered,
            e => NoHash::Unreadable(e.to_string()),
        })?;
    keep_hash(&kept_at, &Kept { path: path.to_string(), size, hash: hash.clone() });
    Ok(hash)
}

/// Finds the game an item is at the service, and the source that asked. The answer that isn't a
/// game is a whole reply.
async fn find(
    app: &App,
    host: &HostClient,
    it: &Item,
    game: &Game,
    time: Duration,
) -> Result<(Arc<RetroAchievements>, Arc<RaGame>), Box<AchievementsAnswer>> {
    let consoles = ra_consoles(&game.console);
    if consoles.is_empty() || game.files.is_empty() || is_disc(game.path()) {
        return Err(Box::new(AchievementsAnswer::without_game(
            UNSUPPORTED,
            "Achievements can't be looked up for this console's games yet.",
        )));
    }
    let Some(worker) = app.worker() else { return Err(Box::new(no_key())) };
    let w = worker.clone();
    let Ok(keys) = tokio::task::spawn_blocking(move || w.current_keys()).await else { return Err(Box::new(no_key())) };
    let ra = worker.achievements(keys.get(KEY).map_or("", String::as_str));
    let on = saved_source_order(app).iter().any(|o| o.id == ra.about().id && o.on);
    if !on || !source_usable(&ra.about(), &keys) {
        return Err(Box::new(no_key()));
    }
    let ctx = Ctx::background().with_timeout(time);
    let hash = match hash_of(app, host, it, game).await {
        Ok(h) => h,
        Err(NoHash::NotCovered) => {
            return Err(Box::new(AchievementsAnswer::without_game(UNSUPPORTED, "Achievements can't be looked up for this game's file.")));
        }
        Err(NoHash::Unreadable(e)) => {
            tracing::info!(cat = "games", item = game.id, err = %e, "achievements: no checksum");
            return Err(Box::new(AchievementsAnswer::without_game(ERROR, "This game's file couldn't be read to find its achievements.")));
        }
    };
    let asked = ra.clone();
    let found = tokio::task::spawn_blocking(move || {
        let (id, _) = asked.find_game(&ctx, consoles, &hash)?;
        asked.game(&ctx, id)
    })
    .await;
    match found {
        Ok(Ok(g)) => Ok((ra, g)),
        Ok(Err(e)) => {
            let ans = error_answer(&e);
            if ans.state == ERROR {
                tracing::info!(cat = "games", item = game.id, err = %e, "achievements");
            }
            Err(Box::new(ans))
        }
        Err(e) => {
            tracing::info!(cat = "games", item = game.id, err = %e, "achievements");
            Err(Box::new(error_answer(&MetaError::other(e.to_string()))))
        }
    }
}

/// GET /items/{id}/achievements: the answer is always 200; the state says what is wrong.
pub async fn do_list(app: &App, host: &HostClient, id: &str) -> Done {
    let it = visible_item(host, game_id(id)?).await?;
    let game = Game::of(&it).ok_or_else(|| Fail::not_found("not found"))?;
    let ans = match find(app, host, &it, &game, LIST_TIME).await {
        Ok((_, g)) => AchievementsAnswer {
            state: OK.into(),
            game: Some(AchievementsGame { id: g.id.into(), title: g.title.clone(), url: g.url(), points: g.points.into() }),
            achievements: g
                .achievements
                .iter()
                .map(|a| AchievementView {
                    id: a.id.into(),
                    title: a.title.clone(),
                    description: a.description.clone(),
                    points: a.points.into(),
                    badge: if a.badge.is_empty() {
                        String::new()
                    } else {
                        format!("{ROUTE_BASE}/items/{}/achievements/badge/{}", game.id, a.badge)
                    },
                })
                .collect(),
            message: String::new(),
        },
        Err(ans) => *ans,
    };
    Ok((200, json!(ans)))
}

/// GET /items/{id}/achievements/badge/{badge}: one of the game's achievement pictures, greyed out.
/// Only the game's own pictures are fetched.
pub async fn do_badge(app: &App, host: &HostClient, id: &str, badge: &str) -> Result<Response, Fail> {
    let it = visible_item(host, game_id(id)?).await?;
    let game = Game::of(&it).ok_or_else(|| Fail::not_found("not found"))?;
    if !valid_badge(badge) {
        return Err(Fail::bad("bad badge name"));
    }
    let no_badge = || Fail::not_found("no such badge");
    let (ra, g) = find(app, host, &it, &game, BADGE_TIME).await.map_err(|_| no_badge())?;
    if !g.has_badge(badge) {
        return Err(no_badge());
    }
    let (name, ctx) = (badge.to_string(), Ctx::background().with_timeout(BADGE_TIME));
    let b = tokio::task::spawn_blocking(move || ra.badge(&ctx, &name)).await.map_err(|_| no_badge())?.map_err(|_| no_badge())?;
    let h = [
        (header::CONTENT_TYPE, "image/png".to_string()),
        (header::CACHE_CONTROL, "private, max-age=604800".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
    ];
    Ok((StatusCode::OK, h, b).into_response())
}

async fn list(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    crate::web::Who::of(&app, &cx)?;
    Ok(done(do_list(&app, cx.host(), &id).await))
}
async fn badge(State(app): AppState, cx: Cx, Path((id, b)): Path<(String, String)>) -> Result<Response, Problem> {
    crate::web::Who::of(&app, &cx)?;
    Ok(do_badge(&app, cx.host(), &id, &b).await.unwrap_or_else(IntoResponse::into_response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testhost::serve;
    use crate::worker::Worker;
    use serde_json::Value;
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, Ordering};
    use witty::host::{GetItemParams, HostApi, ItemFile, Secret};
    use wittyplay_meta::http::mock::MockHttp;
    use wittyplay_meta::{Request, Response as NetResponse};

    const KEY_VALUE: &str = "achievements-test-key";

    struct Host {
        items: BTreeMap<i64, Item>,
        files: HashMap<i64, Vec<u8>>,
        hidden: Mutex<Vec<i64>>,
        key: Mutex<Option<String>>,
        reads: AtomicI64,
    }

    struct Hosted(Arc<Host>);

    impl HostApi for Hosted {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
            let n: i64 = id.parse().unwrap_or(0);
            match self.0.items.get(&n) {
                Some(it) if !self.0.hidden.lock().unwrap().contains(&n) => Ok(it.clone()),
                _ => Err(Problem::new(404, "WM404", "no such item", "")),
            }
        }
        async fn read_item_file(&self, (): (), _: HeaderMap, id: String, _index: i64, _: ReadItemFileParams) -> Result<Response, Problem> {
            self.0.reads.fetch_add(1, Ordering::SeqCst);
            let n: i64 = id.parse().unwrap_or(0);
            match self.0.files.get(&n) {
                Some(b) => Ok((StatusCode::OK, b.clone()).into_response()),
                None => Err(Problem::new(404, "WM404", "no such file", "")),
            }
        }
        async fn get_secret(&self, (): (), name: String) -> Result<Secret, Problem> {
            match (name.as_str(), self.0.key.lock().unwrap().clone()) {
                (KEY, Some(value)) => Ok(Secret { name, value }),
                _ => Err(Problem::new(404, "WM404", "no", "")),
            }
        }
    }

    fn game(id: i64, console: &str, file: &str, size: usize) -> Item {
        Item {
            id: id.to_string(),
            library: "1".into(),
            kind: "game".into(),
            module: Some("wittyplay".into()),
            module_kind: Some("game".into()),
            title: "Test Cart".into(),
            fields: [("wittyplay.console".to_string(), json!(console))].into(),
            files: vec![ItemFile { index: 0, name: file.into(), path: file.into(), size: size as i64, mime: None, ..Default::default() }],
            ..Default::default()
        }
    }

    fn query(r: &Request, k: &str) -> String {
        r.url
            .split_once('?')
            .map(|x| x.1)
            .unwrap_or("")
            .split('&')
            .find_map(|kv| kv.strip_prefix(&format!("{k}=")))
            .unwrap_or("")
            .to_string()
    }

    /// The service as a fake: one console's list, one game, one badge; the key is checked.
    fn service(lists: Arc<AtomicI64>, hash: String) -> Arc<MockHttp> {
        Arc::new(MockHttp::new(move |r| {
            let path = r.url.split_once("://").map(|x| x.1).unwrap_or("").split('?').next().unwrap_or("").to_string();
            if path.ends_with("/Badge/4321_lock.png") {
                return NetResponse::new(200, [b"\x89PNG\r\n\x1a\n".as_slice(), b"badge"].concat());
            }
            if query(r, "y") != KEY_VALUE {
                return NetResponse::new(401, "{}");
            }
            if path.ends_with("/API/API_GetGameList.php") {
                lists.fetch_add(1, Ordering::SeqCst);
                let body =
                    format!(r#"[{{"Title":"Test Cart","ID":777,"ConsoleID":7,"NumAchievements":1,"Points":25,"Hashes":["{hash}"]}}]"#);
                return NetResponse::new(200, body);
            }
            if path.ends_with("/API/API_GetGameExtended.php") {
                return NetResponse::new(
                    200,
                    r#"{"ID":777,"Title":"Test Cart","Achievements":{"1":{"ID":1,"Title":"Begin","Description":"Start the game","Points":25,"BadgeName":"4321","DisplayOrder":0}}}"#,
                );
            }
            NetResponse::new(404, "")
        }))
    }

    /// No key, then a key; the game is found by its file's checksum, asked of
    /// the service once, and its badge comes through; a disc, an archive and a game nobody may see are
    /// answered as they were.
    #[tokio::test]
    async fn item_achievements() {
        let cart = b"made-up cartridge bytes ".repeat(100);
        let hash = {
            use md5::{Digest, Md5};
            Md5::digest(&cart).iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let mut rom = b"NES\x1a\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec();
        rom.extend_from_slice(&cart);
        let mut host = Host {
            items: BTreeMap::new(),
            files: HashMap::new(),
            hidden: Mutex::new(vec![]),
            key: Mutex::new(None),
            reads: AtomicI64::new(0),
        };
        host.items.insert(7, game(7, "nes", "Test Cart.nes", rom.len()));
        host.items.insert(8, game(8, "ps1", "Disc.cue", 100));
        host.items.insert(9, game(9, "nes", "Packed.zip", 100));
        host.files.insert(7, rom);
        let host = Arc::new(host);
        let (_dir, client) = serve(Hosted(host.clone())).await;
        let data = tempfile::tempdir().unwrap();
        let app = Arc::new(App::new(Some(data.path().to_path_buf())));
        let lists = Arc::new(AtomicI64::new(0));
        let net = service(lists.clone(), hash);
        let builder: crate::meta_sources::Builder = Arc::new(|_| (vec![], None));
        let worker = Worker::new(app.clone(), client.clone(), tokio::runtime::Handle::current(), net.clone(), Some(builder));
        app.worker_slot().set(worker.clone()).ok();

        let get = |id: &'static str| {
            let (app, client) = (app.clone(), client.clone());
            async move { do_list(&app, &client, id).await }
        };
        let (code, a) = get("7").await.unwrap();
        assert_eq!((code, a["state"].clone(), a["game"].clone()), (200, json!("nokey"), Value::Null), "no key: {a}");

        *host.key.lock().unwrap() = Some(KEY_VALUE.to_string());
        let w = worker.clone();
        tokio::task::spawn_blocking(move || w.read_keys()).await.unwrap();
        let (code, a) = get("7").await.unwrap();
        assert_eq!(
            (code, a["state"].clone(), a["game"]["id"].clone(), a["achievements"].as_array().map(Vec::len)),
            (200, json!("ok"), json!(777), Some(1)),
            "{a}"
        );
        assert_eq!(a["achievements"][0]["badge"], "/api/v2/modules/wittyplay/items/7/achievements/badge/4321");
        let body = a.to_string();
        assert!(!body.contains(KEY_VALUE) && !body.contains("/API"), "gives away a key or the service: {body}");
        get("7").await.unwrap();
        assert_eq!(lists.load(Ordering::SeqCst), 1, "the console's list was fetched more than once");
        assert_eq!(host.reads.load(Ordering::SeqCst), 1, "the game's file was read again for a checksum already kept");
        assert!(
            std::fs::read_dir(gamemeta_cache(&app).join("retroachievements").join("hashes")).unwrap().count() == 1,
            "the checksum is kept"
        );

        let b = do_badge(&app, &client, "7", "4321").await.unwrap();
        assert_eq!((b.status(), b.headers()[header::CONTENT_TYPE].to_str().unwrap()), (StatusCode::OK, "image/png"));
        assert_eq!(do_badge(&app, &client, "7", "9999").await.unwrap_err().status, 404, "another game's badge");
        assert_eq!(do_badge(&app, &client, "7", "../x").await.unwrap_err().status, 400);

        let (_, a) = get("8").await.unwrap();
        assert_eq!(a["state"], "unsupported", "a disc: {a}");
        let (_, a) = get("9").await.unwrap();
        assert_eq!(a["state"], "unsupported", "an archive: {a}");
        host.hidden.lock().unwrap().push(7);
        assert_eq!(get("7").await.unwrap_err().status, 404, "a game someone can't see");
    }

    /// A key off the saved list switches achievements off, and a file the host can't give says so.
    #[tokio::test]
    async fn switched_off_or_unreadable() {
        let mut host = Host {
            items: BTreeMap::new(),
            files: HashMap::new(),
            hidden: Mutex::new(vec![]),
            key: Mutex::new(Some(KEY_VALUE.to_string())),
            reads: AtomicI64::new(0),
        };
        host.items.insert(7, game(7, "nes", "Lost.nes", 100));
        let host = Arc::new(host);
        let (_dir, client) = serve(Hosted(host.clone())).await;
        let data = tempfile::tempdir().unwrap();
        let app = Arc::new(App::new(Some(data.path().to_path_buf())));
        let net = service(Arc::new(AtomicI64::new(0)), "0".repeat(32));
        let builder: crate::meta_sources::Builder = Arc::new(|_| (vec![], None));
        let worker = Worker::new(app.clone(), client.clone(), tokio::runtime::Handle::current(), net, Some(builder));
        app.worker_slot().set(worker).ok();
        let (_, a) = do_list(&app, &client, "7").await.unwrap();
        assert_eq!(a["state"], "error", "the file can't be read: {a}");
        assert_eq!(a["message"], "This game's file couldn't be read to find its achievements.");
        app.set_config(
            crate::meta_sources::CFG_GAME_SOURCES,
            Some(&vec![crate::meta_sources::SourceSetting { id: "retroachievements".into(), on: false }]),
        )
        .unwrap();
        let (_, a) = do_list(&app, &client, "7").await.unwrap();
        assert_eq!(a["state"], "nokey", "switched off: {a}");
    }
}
