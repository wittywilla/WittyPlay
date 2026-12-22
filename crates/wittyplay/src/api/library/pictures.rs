// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How WittyPlay pictures games (Go's api/gamepictures.go): box art fitted or filled, or drawn in a
//! cartridge or case. A person's own choices live in their profile; WittyPlay's are here: its
//! default and per-console looks (setting `pictures`), and per-game looks an administrator chose or
//! a `.wittyplay` file gives. The file format is docs/specs/wittyplay-file.md.

use crate::api::AppState;
use crate::app::App;
use crate::gameitem::{GAME_KIND, Game, game_of, item_console, path_base};
use crate::web::{Done, Fail, Who, body, done, path_int};
use bytes::Bytes;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use witty::host::{HostClient, ListItemsParams};
use witty::web::{IntoResponse, Path, Response, Router, StatusCode, get, header, post, put};
use witty::{Cx, Problem};
use wittyplay_file::{CASE_STYLES, Doc, EXT, Error as FileError, Look, MAX_GAMES, MAX_NAME, MAX_SIZE, MEDIA_TYPE, Match, VERSION};

/// Where a game's look came from.
pub const PICTURE_BY_ADMIN: &str = "admin";
/// A `.wittyplay` file's.
pub const PICTURE_BY_FILE: &str = "file";

/// The setting that holds WittyPlay's own `.wittyplay` document: its default and per-console looks.
const CFG_PICTURES: &str = "pictures";

/// The most one check of a `.wittyplay` file asks the server. Matching by file name is a search and
/// then a question for each game found, so a file of 2,000 such games could otherwise ask about
/// 200,000 times, and anyone may check a file.
pub const MATCH_CALLS_PER_CHECK: usize = 1000;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/pictures", get(pictures).put(pictures_put))
        .route("/games/pictures/file", get(pictures_file))
        .route("/games/pictures/check", post(check))
        .route("/games/{id}/picture", put(picture_put))
}

/// What a request may still ask the server; `None` asks without limit.
pub struct CallBudget(Option<usize>);

impl CallBudget {
    /// A budget of `n` calls.
    pub fn of(n: usize) -> CallBudget {
        CallBudget(Some(n))
    }

    /// No limit.
    pub fn none() -> CallBudget {
        CallBudget(None)
    }

    fn take(&mut self) -> bool {
        match &mut self.0 {
            None => true,
            Some(0) => false,
            Some(n) => {
                *n -= 1;
                true
            }
        }
    }

    /// The budget is used up.
    pub fn spent(&self) -> bool {
        self.0 == Some(0)
    }
}

fn file_fail(e: FileError) -> Fail {
    if e == FileError::TooBig { Fail::new(413, "PLAY413", e.to_string()) } else { Fail::bad(e.to_string()) }
}

fn db_fail(e: rusqlite::Error) -> Fail {
    Fail::failed("WittyPlay can't read that", e)
}

/// Keeps one game's look from one source; an empty look takes it away.
pub fn set_game_picture(app: &App, item: i64, source: &str, mut l: Look) -> Result<(), Fail> {
    l.extra.clear();
    let db = app.db()?;
    let c = db.lock();
    if l.is_empty() {
        c.execute("DELETE FROM wittyplay_game_pictures WHERE item_id = ? AND source = ?", params![item, source]).map_err(db_fail)?;
        return Ok(());
    }
    let b = serde_json::to_string(&l).map_err(|e| Fail::failed("WittyPlay can't keep that", e))?;
    c.execute(
        "INSERT INTO wittyplay_game_pictures(item_id, source, look, updated_at) VALUES(?,?,?,strftime('%s','now'))
         ON CONFLICT(item_id, source) DO UPDATE SET look = excluded.look, updated_at = excluded.updated_at",
        params![item, source, b],
    )
    .map_err(db_fail)?;
    Ok(())
}

/// Every game's look, by item: an administrator's choice over a file's, field by field.
pub fn game_pictures(app: &App) -> Result<BTreeMap<i64, Look>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut st =
        c.prepare("SELECT item_id, source, look FROM wittyplay_game_pictures ORDER BY item_id, source = 'admin' DESC").map_err(db_fail)?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(2)?))).map_err(db_fail)?;
    let mut out: BTreeMap<i64, Look> = BTreeMap::new();
    for r in rows {
        let (id, raw) = r.map_err(db_fail)?;
        let Ok(mut l) = serde_json::from_str::<Look>(&raw) else { continue };
        l.extra.clear();
        let was = out.remove(&id).unwrap_or_default();
        out.insert(id, was.over(&l));
    }
    Ok(out)
}

/// One game's look from one source, if there is one.
pub fn game_picture_from(app: &App, item: i64, source: &str) -> Result<Look, Fail> {
    let db = app.db()?;
    let raw: Option<String> = db
        .lock()
        .query_row("SELECT look FROM wittyplay_game_pictures WHERE item_id = ? AND source = ?", params![item, source], |r| r.get(0))
        .optional()
        .map_err(db_fail)?;
    let Some(raw) = raw else { return Ok(Look::default()) };
    let mut l: Look = serde_json::from_str(&raw).map_err(|e| Fail::failed("WittyPlay can't read that", e))?;
    l.extra.clear();
    Ok(l)
}

/// WittyPlay's own `.wittyplay` document, or an empty one.
pub fn server_pictures(app: &App) -> Doc {
    let raw: Option<Value> = app.config(CFG_PICTURES).ok().flatten();
    raw.and_then(|v| serde_json::to_vec(&v).ok()).and_then(|b| Doc::parse(&b).ok()).unwrap_or_else(|| Doc::new(VERSION))
}

/// Keeps WittyPlay's own document: its default and consoles. Its games are kept per game instead
/// (`set_game_picture`), so they're dropped here.
pub fn set_server_pictures(app: &App, d: &Doc) -> Result<(), Fail> {
    let mut keep = d.clone();
    keep.games.clear();
    keep.version = VERSION;
    keep.validate().map_err(file_fail)?;
    app.set_config(CFG_PICTURES, Some(&keep.to_value()))
}

/// Finds the games a `.wittyplay` entry is for, among the server's games: by its id, or by its file
/// name and title (and console, when it says one). At most `limit`. The server is asked as
/// WittyPlay (`module`), at most as often as `b` allows; the caller checks who may see them.
pub async fn game_match(module: &HostClient, m: &Match, limit: usize, b: &mut CallBudget) -> Result<Vec<i64>, Fail> {
    async fn check(module: &HostClient, m: &Match, id: i64, b: &mut CallBudget) -> Result<bool, Fail> {
        if !b.take() {
            return Ok(false);
        }
        let it = match module.get_item(&id.to_string(), &Default::default()).await {
            Ok(it) => it,
            Err(p) if p.status == 404 => return Ok(false),
            Err(p) => return Err(Fail::from_host(&p)),
        };
        let file = it.files.first().map(|f| path_base(&f.path).to_string()).unwrap_or_default();
        Ok(it.kind == GAME_KIND && m.matches(it.id.parse().unwrap_or(0), &item_console(&it), &file, &it.title))
    }
    if m.item > 0 {
        return Ok(if check(module, m, m.item, b).await? { vec![m.item] } else { vec![] });
    }
    let mut search = m.title.trim().to_string();
    if search.is_empty() && !m.file.is_empty() {
        search = wittyplay_meta::names::clean_name(&base_name(&m.file)).0;
    }
    if search.is_empty() || !b.take() {
        return Ok(vec![]);
    }
    let page = module
        .list_items(&ListItemsParams { kind: Some(GAME_KIND.into()), q: Some(search), limit: Some(500), ..Default::default() })
        .await
        .map_err(|p| Fail::from_host(&p))?;
    let (mut out, mut asked) = (Vec::new(), 0);
    for it in page.items {
        if out.len() >= limit {
            break;
        }
        let Ok(id) = it.id.parse::<i64>() else { continue };
        if !m.title.is_empty() && !it.title.trim().eq_ignore_ascii_case_unicode(m.title.trim()) {
            continue;
        }
        if !m.console.is_empty() && item_console(&it) != m.console {
            continue;
        }
        if m.file.is_empty() {
            if m.matches(id, &item_console(&it), "", &it.title) {
                out.push(id);
            }
            continue;
        }
        // The file name is only on the item itself.
        asked += 1;
        if asked > 100 || b.spent() {
            break;
        }
        if check(module, m, id, b).await? {
            out.push(id);
        }
    }
    Ok(out)
}

trait EqUnicode {
    fn eq_ignore_ascii_case_unicode(&self, o: &str) -> bool;
}

impl EqUnicode for str {
    fn eq_ignore_ascii_case_unicode(&self, o: &str) -> bool {
        self.to_lowercase() == o.to_lowercase()
    }
}

/// A file name without its extension (Go's gameBaseName).
pub fn base_name(f: &str) -> String {
    let b = path_base(f);
    match b.rfind('.') {
        Some(i) if i > 0 => b[..i].to_string(),
        _ => b.to_string(),
    }
}

/// Keeps the games of `ids` the person asking may see.
pub async fn visible_ids(host: &HostClient, ids: &[i64]) -> Result<std::collections::BTreeSet<i64>, Fail> {
    let mut out = std::collections::BTreeSet::new();
    for chunk in ids.chunks(500) {
        let list = chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let page = host
            .list_items(&ListItemsParams { ids: Some(list), kind: Some(GAME_KIND.into()), limit: Some(500), ..Default::default() })
            .await
            .map_err(|p| Fail::from_host(&p))?;
        out.extend(page.items.iter().filter(|i| i.kind == GAME_KIND).filter_map(|i| i.id.parse::<i64>().ok()));
    }
    Ok(out)
}

/// Reads a `.wittyplay` file sent as a request's body, refusing anything over the limit.
fn read_wittyplay(raw: &[u8]) -> Result<Doc, Fail> {
    if raw.len() > MAX_SIZE {
        return Err(file_fail(FileError::TooBig));
    }
    Doc::parse(raw).map_err(file_fail)
}

/// GET /games/pictures: WittyPlay's own document (default and consoles), and the games it has a
/// look for that this account may see, by id. The case styles WittyPlay draws come too.
pub async fn do_pictures(app: &App, host: &HostClient) -> Done {
    let all = game_pictures(app)?;
    let ids: Vec<i64> = all.keys().copied().collect();
    let seen =
        visible_ids(host, &ids).await.map_err(|f| f.or_else_host(502, "PLAY502", "the server couldn't say which games you can see"))?;
    let games: BTreeMap<String, &Look> = all.iter().filter(|(id, _)| seen.contains(id)).map(|(id, l)| (id.to_string(), l)).collect();
    Ok((200, json!({"server": server_pictures(app).to_value(), "games": games, "caseStyles": CASE_STYLES})))
}

/// PUT /games/pictures: a `.wittyplay` document for the whole server. Its default and consoles
/// become WittyPlay's; each of its games is applied to the games here it matches, as an
/// administrator's choice.
pub async fn do_pictures_put(app: &App, module: &HostClient, who: &Who, raw: &[u8]) -> Done {
    who.admin_only()?;
    let d = read_wittyplay(raw)?;
    set_server_pictures(app, &d)?;
    let (mut applied, mut unmatched) = (0, 0);
    for g in &d.games {
        let ids = game_match(module, &g.match_, 50, &mut CallBudget::none())
            .await
            .map_err(|f| f.or_else_host(502, "PLAY502", "the server couldn't say which games these are"))?;
        if ids.is_empty() {
            unmatched += 1;
        }
        for id in ids {
            let was = game_picture_from(app, id, PICTURE_BY_ADMIN).unwrap_or_default();
            set_game_picture(app, id, PICTURE_BY_ADMIN, g.look.clone().over(&was))?;
            applied += 1;
        }
    }
    tracing::info!(cat = "games", by = who.id, games = applied, unmatched, "wittyplay: game pictures saved");
    Ok((200, json!({"server": server_pictures(app).to_value(), "applied": applied, "unmatched": unmatched})))
}

/// GET /games/pictures/file: WittyPlay's choices as a `.wittyplay` file to download: its default, its
/// consoles, and every game an administrator chose for, matched by file name, title and console
/// (and this server's id) so another server can find them.
pub async fn do_pictures_file(app: &App, module: &HostClient, who: &Who) -> Result<Vec<u8>, Fail> {
    who.admin_only()?;
    let mut d = server_pictures(app);
    d.generator = "WittyPlay".into();
    let list: Vec<(i64, String)> = {
        let db = app.db()?;
        let c = db.lock();
        let mut st =
            c.prepare("SELECT item_id, look FROM wittyplay_game_pictures WHERE source = ? ORDER BY item_id LIMIT ?").map_err(db_fail)?;
        let rows = st.query_map(params![PICTURE_BY_ADMIN, MAX_GAMES as i64], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_fail)?;
        rows.collect::<Result<_, _>>().map_err(db_fail)?
    };
    let mut games: Vec<(String, wittyplay_file::Game)> = Vec::new();
    for (id, raw) in list {
        let Ok(it) = module.get_item(&id.to_string(), &Default::default()).await else { continue }; // gone, or the server can't say
        let Ok(look) = serde_json::from_str::<Look>(&raw) else { continue };
        let mut m = Match { item: id, title: it.title.clone(), console: item_console(&it), ..Default::default() };
        if let Some(f) = it.files.first() {
            m.file = path_base(&f.path).to_string();
        }
        if m.file.len() > MAX_NAME {
            m.file.clear();
        }
        if m.title.len() > MAX_NAME {
            m.title.clear();
        }
        games.push((it.title.to_lowercase(), wittyplay_file::Game { match_: m, look }));
    }
    games.sort_by(|a, b| a.0.cmp(&b.0));
    d.games = games.into_iter().map(|g| g.1).collect();
    d.encode().map_err(|e| Fail::failed("WittyPlay can't write that", e))
}

/// POST /games/pictures/check: reads a `.wittyplay` file for someone about to import it into their
/// own choices. It says whether the file is valid and, for each of its games, which of this
/// account's games it matches.
pub async fn do_pictures_check(host: &HostClient, module: &HostClient, raw: &[u8]) -> Done {
    let d = read_wittyplay(raw)?;
    let mut matches: Vec<Vec<i64>> = Vec::with_capacity(d.games.len());
    let mut budget = CallBudget::of(MATCH_CALLS_PER_CHECK);
    for g in &d.games {
        if budget.spent() {
            matches.push(vec![]);
            continue;
        }
        let ids = game_match(module, &g.match_, 50, &mut budget)
            .await
            .map_err(|f| f.or_else_host(502, "PLAY502", "the server couldn't say which games these are"))?;
        let seen =
            visible_ids(host, &ids).await.map_err(|f| f.or_else_host(502, "PLAY502", "the server couldn't say which games you can see"))?;
        matches.push(ids.into_iter().filter(|i| seen.contains(i)).collect());
    }
    // partial: the check stopped asking before the end, and the games left have no matches yet.
    Ok((200, json!({"doc": d.to_value(), "matches": matches, "partial": budget.spent()})))
}

/// PUT /games/{id}/picture {picture, case, label}: an administrator's look for one game, for
/// everyone on this server; an empty one takes it away.
pub async fn do_picture_put(app: &App, host: &HostClient, who: &Who, id: i64, raw: &[u8]) -> Done {
    who.admin_only()?;
    let g: Game = game_of(host, id, "game not found").await?;
    let l: Look = body(raw, 1 << 20)?;
    let mut probe = Doc::new(VERSION);
    probe.default = Some(l.clone());
    probe.validate().map_err(file_fail)?;
    set_game_picture(app, g.id, PICTURE_BY_ADMIN, l)?;
    let got = game_picture_from(app, g.id, PICTURE_BY_ADMIN)?;
    Ok((200, serde_json::to_value(&got).unwrap_or(Value::Null)))
}

async fn pictures(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    Ok(done(do_pictures(&app, cx.host()).await))
}

async fn pictures_put(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_pictures_put(&app, cx.host_as_module(), &who, &raw).await))
}

async fn pictures_file(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(match do_pictures_file(&app, cx.host_as_module(), &who).await {
        Ok(b) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, MEDIA_TYPE.to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"server-game-pictures{EXT}\"")),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            b,
        )
            .into_response(),
        Err(f) => f.into_response(),
    })
}

async fn check(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    Ok(done(do_pictures_check(cx.host(), cx.host_as_module(), &raw).await))
}

async fn picture_put(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("game not found")))) };
    Ok(done(do_picture_put(&app, cx.host(), &who, id, &raw).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testhost::serve;
    use witty::host::{HostApi, Item, ItemFile, ItemPage};

    struct Games;

    fn item(id: &str, title: &str, file: &str, console: &str) -> Item {
        let mut it = Item { id: id.into(), library: "1".into(), kind: "game".into(), title: title.into(), ..Default::default() };
        it.files.push(ItemFile { path: file.into(), ..Default::default() });
        it.fields.insert(crate::gameitem::FIELD_CONSOLE.into(), console.into());
        it
    }

    impl HostApi for Games {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _: witty::host::GetItemParams) -> Result<Item, Problem> {
            match id.as_str() {
                "5" => Ok(item("5", "Alpha Quest", "snes/Alpha Quest.sfc", "snes")),
                "6" => Ok(item("6", "Beta Run", "nes/Beta Run.nes", "nes")),
                _ => Err(Problem::new(404, "WM404", "no", "")),
            }
        }
        async fn list_items(&self, (): (), q: witty::host::ListItemsParams) -> Result<ItemPage, Problem> {
            let all = [item("5", "Alpha Quest", "snes/Alpha Quest.sfc", "snes"), item("6", "Beta Run", "nes/Beta Run.nes", "nes")];
            let ids: Option<Vec<String>> = q.ids.map(|s| s.split(',').map(str::to_string).collect());
            let items = all
                .into_iter()
                .filter(|i| ids.as_ref().is_none_or(|v| v.contains(&i.id)))
                .filter(|i| q.q.as_ref().is_none_or(|s| i.title.to_lowercase().contains(&s.to_lowercase())))
                .collect();
            Ok(ItemPage { items, next: None })
        }
    }

    fn app() -> (tempfile::TempDir, App) {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(Some(d.path().to_path_buf()));
        (d, a)
    }

    /// An administrator's look for a game, a file's, and the document for the whole server
    /// (Go TestGamePicturesAPI).
    #[tokio::test]
    async fn game_pictures_api() {
        let (_h, host) = serve(Games).await;
        let (_d, app) = app();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let plain = Who { id: 2, ..Default::default() };
        assert_eq!(do_picture_put(&app, &host, &plain, 5, br#"{"picture":"filled"}"#).await.unwrap_err().status, 403);
        assert_eq!(do_picture_put(&app, &host, &admin, 99, br#"{"picture":"filled"}"#).await.unwrap_err().status, 404);
        assert_eq!(do_picture_put(&app, &host, &admin, 5, br#"{"picture":"nonsense"}"#).await.unwrap_err().status, 400);
        let (_, v) = do_picture_put(&app, &host, &admin, 5, br#"{"picture":"filled","label":"logo"}"#).await.unwrap();
        assert_eq!((v["picture"].clone(), v["label"].clone()), (json!("filled"), json!("logo")));
        let (_, v) = do_pictures(&app, &host).await.unwrap();
        assert_eq!(v["games"]["5"]["picture"], "filled");
        assert!(v["caseStyles"].as_array().unwrap().len() > 2);
        // an empty look takes it away
        let (_, v) = do_picture_put(&app, &host, &admin, 5, b"{}").await.unwrap();
        assert_eq!(v, json!({}));
        assert!(do_pictures(&app, &host).await.unwrap().1["games"].as_object().unwrap().is_empty());
        // a document for the server: its default and consoles kept, its games applied where they match
        let doc = br#"{"wittyplay":2,"default":{"picture":"fitted"},"consoles":{"snes":{"case":"auto"}},
            "games":[{"match":{"title":"Alpha Quest"},"picture":"filled"},{"match":{"title":"Nothing Like It"},"picture":"filled"}]}"#;
        assert_eq!(do_pictures_put(&app, &host, &plain, doc).await.unwrap_err().status, 403);
        let (_, v) = do_pictures_put(&app, &host, &admin, doc).await.unwrap();
        assert_eq!((v["applied"].clone(), v["unmatched"].clone()), (json!(1), json!(1)));
        assert_eq!(v["server"]["default"]["picture"], "fitted");
        let e = do_pictures_put(&app, &host, &admin, b"not json").await.unwrap_err();
        assert_eq!(e.status, 400);
        let big = vec![b' '; MAX_SIZE + 1];
        assert_eq!(do_pictures_put(&app, &host, &admin, &big).await.unwrap_err().status, 413);
        // the file to download names the game the way another server can find it
        let b = do_pictures_file(&app, &host, &admin).await.unwrap();
        let d = Doc::parse(&b).unwrap();
        assert_eq!(d.games.len(), 1);
        assert_eq!(
            (d.games[0].match_.title.as_str(), d.games[0].match_.file.as_str(), d.games[0].match_.console.as_str()),
            ("Alpha Quest", "Alpha Quest.sfc", "snes")
        );
    }

    /// A check of a file says which games it matches, and stops asking at the budget
    /// (Go TestPicturesCheckBudget).
    #[tokio::test]
    async fn check_matches_and_stops_at_its_budget() {
        let (_h, host) = serve(Games).await;
        let doc = br#"{"wittyplay":2,"games":[{"match":{"file":"Beta Run.nes"},"picture":"filled"},{"match":{"item":5},"picture":"filled"},{"match":{"item":77},"picture":"filled"}]}"#;
        let (_, v) = do_pictures_check(&host, &host, doc).await.unwrap();
        assert_eq!(v["matches"], json!([[6], [5], []]));
        assert_eq!(v["partial"], false);
        let mut b = CallBudget::of(1);
        let m = Match { file: "Beta Run.nes".into(), ..Default::default() };
        assert!(game_match(&host, &m, 50, &mut b).await.unwrap().is_empty(), "the search used the only call");
        assert!(b.spent());
    }
}
