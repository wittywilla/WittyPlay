// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a game's own files say about it, on every scan and for the editor and the conversion.
//!
//! `Made Up Quest (USA).wittyplay`, or `Made Up Quest (USA).sfc.wittyplay`, beside
//! `Made Up Quest (USA).sfc` is read on every scan. Its look is the game's, and, when it was made for
//! this dump or can't tell, its details and pictures are the owner's own and stand over what sources find, its core
//! becomes the game's core when the game has none chosen yet, and its controls are the game's defaults. A file made
//! for another dump is flagged and nothing in it is used but its look. What it doesn't say, the game's NFO and its
//! entry in the folder's gamelist.xml do, in a library whose NFO files are read.
//!
//! What each scan found is kept in `wittyplay_sidecars`, so the editor and the setup's conversion can say which
//! games have one and which were flagged. A scan writes nothing beside a game: only an administrator's
//! editor or conversion does that (`api::sidecar`, `api::convert`).

use crate::api::cores::core_fits_console;
use crate::api::library::image_type;
use crate::api::library::pictures::{PICTURE_BY_FILE, server_pictures, set_game_picture};
use crate::app::App;
use crate::beside::Shelf;
use crate::decide::game_core_choice;
use crate::details::image_name;
use crate::worker::answers_in_order;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use witty::host::HostClient;
use wittyplay_core::consoles::by_id;
use wittyplay_file::{
    ControlSet, Controls, Details, Doc, Error, Facts, Identity, Look, MAX_IMAGE, MAX_LIST_ITEMS, Play, Players, Problem, VERSION, Verdict,
    compare,
};
use wittyplay_meta::ages::{new_age, strictest};

/// The largest file whose checksums are worked out for a comparison or an identity.
const HASHED_AT_MOST: i64 = 64 << 20;

/// One game a conversion or the editor works on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConvertGame {
    /// The item's id.
    pub id: i64,
    /// Its console.
    pub console: String,
    /// Its title.
    pub title: String,
}

/// Every problem an error holds, or the error as the one problem.
pub fn problems_of(e: &Error) -> Vec<Problem> {
    match e {
        Error::Problems(p) => p.clone(),
        other => vec![Problem { where_: String::new(), what: other.to_string() }],
    }
}

/// This module's version.
pub fn module_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// What is known of a game's file, to compare with a `.wittyplay`'s identity: its size and the CRC32s the scan worked
/// out, and an MD5 or SHA-1 worked out now for a file small enough when the identity gives only those.
pub async fn game_facts(app: &App, host: &HostClient, shelf: &Shelf, id: Option<&Identity>) -> Facts {
    let mut f = Facts { name: shelf.file.clone(), size: shelf.size, ..Facts::default() };
    let db = app.db().ok();
    let path = db.as_ref().and_then(|db| wittyplay_scan::store::listed_item(db, shelf.item).ok()).map(|l| l.path);
    if let (Some(db), Some(path)) = (&db, path)
        && let Some(v) = wittyplay_scan::store::verdict(db, shelf.library, &path)
    {
        f.more_crc32 = v.crcs.iter().chain(&v.alt_crcs).map(|c| format!("{c:08x}")).collect();
    }
    let Some(id) = id else { return f };
    if !id.crc32.is_empty() && !f.more_crc32.is_empty() {
        return f;
    }
    let want = id.wanted();
    if !want.is_empty()
        && f.size <= HASHED_AT_MOST
        && let Some(h) = shelf.sums(host, &want).await
    {
        (f.crc32, f.md5, f.sha1) = (h.crc32, h.md5, h.sha1);
    }
    f
}

/// How a `.wittyplay` compares with its game.
pub async fn verdict_of(app: &App, host: &HostClient, d: &Doc, shelf: &Shelf) -> Verdict {
    match &d.game {
        Some(g) => compare(g.identity.as_ref(), &game_facts(app, host, shelf, g.identity.as_ref()).await),
        None => Verdict::Unknown,
    }
}

/// One row of `wittyplay_sidecars`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SidecarState {
    /// The file's name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// `same`, `other`, `unknown`; empty when the file couldn't be read.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub verdict: String,
    /// Why the file isn't used.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem: String,
}

/// Keeps what a scan or a save found of a game's `.wittyplay`, or forgets it. `controls` are those it
/// gives, when it's for this dump.
pub fn set_state(app: &App, item: i64, s: Option<&SidecarState>, controls: Option<&Controls>) {
    let Ok(db) = app.db() else { return };
    let c = db.lock();
    let _ = match s {
        None => c.execute("DELETE FROM wittyplay_sidecars WHERE item_id = ?", [item]),
        Some(s) => c.execute(
            "INSERT INTO wittyplay_sidecars(item_id, path, verdict, problem, at, controls) VALUES(?,?,?,?,?,?)
             ON CONFLICT(item_id) DO UPDATE SET path = excluded.path, verdict = excluded.verdict, problem = excluded.problem, at = excluded.at,
               controls = excluded.controls",
            params![
                item,
                s.path,
                s.verdict,
                s.problem,
                crate::worker::unix_now(),
                controls.and_then(|c| serde_json::to_string(c).ok()).unwrap_or_default()
            ],
        ),
    };
}

/// What a scan or a save found of a game's `.wittyplay`.
pub fn state_of(app: &App, item: i64) -> Option<SidecarState> {
    let db = app.db().ok()?;
    db.lock()
        .query_row("SELECT path, verdict, problem FROM wittyplay_sidecars WHERE item_id = ?", [item], |r| {
            Ok(SidecarState { path: r.get(0)?, verdict: r.get(1)?, problem: r.get(2)? })
        })
        .optional()
        .ok()
        .flatten()
}

/// What a game's own `.wittyplay` gives a scan to set on the game.
#[derive(Debug, Clone, Default)]
pub struct Applied {
    /// The title.
    pub title: Option<String>,
    /// The year.
    pub year: Option<i64>,
    /// The other fields, by their names on the item (`wittyplay.overview`, ...).
    pub fields: BTreeMap<String, Value>,
    /// The fields the owner's own files gave, which sources then leave alone (the worker's `edited`).
    pub local: Vec<String>,
    /// The youngest age it is for, by the strictest board they name.
    pub age: Option<i32>,
}

fn first_of(v: &[&str]) -> String {
    v.iter().find(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_default()
}

impl Applied {
    fn put(&mut self, name: &str, v: Value) {
        if !self.local.iter().any(|l| l == name) {
            self.fields.insert(format!("wittyplay.{name}"), v);
            self.local.push(name.to_string());
        }
    }

    /// Takes a file's details, of those no file before it gave.
    fn details(&mut self, m: &Details) {
        if !m.title.is_empty() && self.title.is_none() {
            self.title = Some(m.title.clone());
            self.local.push("title".into());
        }
        if !m.overview.is_empty() {
            self.put("overview", json!(m.overview));
        }
        if let Some(y) = m.year.filter(|_| self.year.is_none()) {
            self.year = Some(y);
            self.local.push("year".into());
        }
        if !m.genres.is_empty() {
            self.put("genres", json!(m.genres));
        }
        if let Some(r) = m.rating {
            self.put("rating", json!(r));
        }
        let studio = first_of(&[&m.developer, &m.publisher]);
        if !studio.is_empty() {
            self.put("studio", json!(studio));
        }
        if let Some(r) = ["ESRB", "PEGI", "CERO", "USK", "ACB"].iter().find_map(|b| m.age_ratings.get(*b).filter(|r| !r.is_empty())) {
            self.put("contentRating", json!(r));
        }
        if self.age.is_none() {
            let ages: Vec<_> = m.age_ratings.iter().filter_map(|(board, r)| new_age(board, r)).collect();
            self.age = strictest(&ages).and_then(|a| a.age);
        }
        if !m.original_title.is_empty() {
            self.put("titles", json!({"native": m.original_title, "english": ""}));
        }
    }
}

/// Reads what is beside a game during a scan: its own `.wittyplay`, then, with `read_nfo`, its NFO and its entry in
/// the folder's gamelist.xml. The pictures beside it the server has taken in already (`Identified.artwork`), so they
/// are only said to be the owner's. Read only, never written. `console` is the game's console.
pub async fn apply(app: &App, host: &HostClient, shelf: &Shelf, title: &str, console: &str, read_nfo: bool) -> Applied {
    let mut out = sidecar_says(app, host, shelf, title, console).await;
    let beside = shelf.beside();
    if read_nfo && (beside.nfo.is_some() || shelf.entry.is_some()) {
        let files = shelf.standard(host, false).await;
        let says = wittyplay_gamefiles::gather(&shelf.base, &beside, shelf.entry.as_deref(), &files);
        if let Ok((Some(d), found)) = says
            && (found.nfo || found.gamelist)
            && let Some(m) = d.localize("").and_then(|a| a.details)
        {
            out.details(&m);
        }
    }
    for (role, kind) in [("boxfront", "poster"), ("fanart", "backdrop")] {
        if beside.picture(role).is_some() && !out.local.iter().any(|l| l == kind) {
            out.local.push(kind.into());
        }
    }
    out
}

async fn sidecar_says(app: &App, host: &HostClient, shelf: &Shelf, title: &str, console: &str) -> Applied {
    let mut out = Applied::default();
    let item = shelf.item;
    let Some(read) = shelf.sidecar(host).await else {
        let _ = set_game_picture(app, item, PICTURE_BY_FILE, Look::default());
        set_state(app, item, None, None);
        return out;
    };
    let mut st = SidecarState { path: shelf.sidecar_name(), ..Default::default() };
    let d = match read {
        Ok(d) => d,
        Err(e) => {
            let _ = set_game_picture(app, item, PICTURE_BY_FILE, Look::default());
            st.problem = e.to_string();
            set_state(app, item, Some(&st), None);
            tracing::info!(cat = "games", item, err = %e, "a .wittyplay beside a game can't be used");
            return out;
        }
    };
    let _ = set_game_picture(app, item, PICTURE_BY_FILE, d.for_game(0, console, &shelf.file, title));
    let v = verdict_of(app, host, &d, shelf).await;
    st.verdict = v.as_str().into();
    if v == Verdict::Other {
        st.problem = "made for another dump of this game (its size or checksum differs): not used".into();
        set_state(app, item, Some(&st), None);
        return out;
    }
    set_state(app, item, Some(&st), d.controls.as_ref());
    let Some(about) = d.localize("") else { return out };
    if let Some(m) = &about.details {
        out.details(m);
    }
    for (role, kind) in [("boxfront", "poster"), ("fanart", "backdrop")] {
        let name = about.artwork.first(role);
        if let Some(b) = d.files.get(name).filter(|_| !name.is_empty())
            && host.put_item_picture(&item.to_string(), kind, image_type(b).unwrap_or("image/jpeg"), b.clone()).await.is_ok()
        {
            out.local.push(kind.into());
        }
    }
    if let Some(pl) = &about.play
        && !pl.core.is_empty()
        && game_core_choice(app, item).is_empty()
        && let Some(c) = by_id(console)
        && core_fits_console(app, &c, &pl.core)
        && let Ok(db) = app.db()
    {
        let _ = db
            .lock()
            .execute("INSERT INTO game_core_choice(item_id, core_id) VALUES(?,?) ON CONFLICT(item_id) DO NOTHING", params![item, pl.core]);
    }
    out
}

/// The controls a game's own `.wittyplay` gives it on its console, with the server's own `.wittyplay`'s under them.
/// `None` when neither gives any. `game_id` 0 asks for the server's alone.
pub fn controls(app: &App, game_id: i64, console: &str) -> Option<ControlSet> {
    let under = server_pictures(app).controls.map(|c| c.for_console(console));
    let own = |db: std::sync::Arc<wittyplay_store::Db>| -> Option<Controls> {
        let raw: String = db.lock().query_row("SELECT controls FROM wittyplay_sidecars WHERE item_id = ?", [game_id], |r| r.get(0)).ok()?;
        serde_json::from_str(&raw).ok()
    };
    match app.db().ok().filter(|_| game_id > 0).and_then(own) {
        Some(c) => Some(c.for_console(console).over(&under.unwrap_or_default())),
        None => under,
    }
}

fn fill(dst: &mut String, v: &str) {
    if dst.is_empty() {
        *dst = v.trim().to_string();
    }
}

/// A game's identity: its name and size, and checksums, worked out for a file small enough or taken from the scan's
/// CRC32.
pub async fn identity_for(app: &App, host: &HostClient, shelf: &Shelf, have: Option<&Identity>) -> Identity {
    let mut id = have.cloned().unwrap_or_default();
    (id.file_name, id.size) = (shelf.file.clone(), shelf.size);
    if id.size <= HASHED_AT_MOST
        && let Some(h) = shelf.sums(host, &["crc32", "md5", "sha1"]).await
    {
        (id.crc32, id.md5, id.sha1) = (h.crc32, h.md5, h.sha1);
        return id;
    }
    if let Ok(Some(r)) = app.game_row(shelf.item)
        && let Some(c) = r.crcs.first()
        && id.crc32.is_empty()
        && r.crc_size == id.size
    {
        id.crc32 = format!("{c:08x}");
    }
    id
}

/// Adds what WittyPlay knows of a game under what the files beside it said.
pub fn library_doc(app: &App, g: &ConvertGame, d: Option<Doc>) -> Doc {
    let mut d = d.unwrap_or_else(|| Doc::new(VERSION));
    let game = d.game.get_or_insert_with(Default::default);
    let m = game.details.get_or_insert_with(Details::default);
    if let Some(w) = app.worker() {
        let set = w.sources();
        if let Ok((answers, _)) = app.game_answers(g.id)
            && let Ok(f) = w.merge_answers(g.id, &answers_in_order(&answers, &set.on))
        {
            let text = |k: &str| f.set.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
            fill(&mut m.title, f.title.as_deref().unwrap_or_default());
            fill(&mut m.overview, &text("overview"));
            if m.year.is_none()
                && let Some(y) = f.year.filter(|y| (1950..=3000).contains(y))
            {
                m.year = Some(y);
            }
            if m.genres.is_empty()
                && let Some(l) = f.set.get("genres").and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
            {
                m.genres = l.into_iter().take(MAX_LIST_ITEMS).collect();
            }
            if m.rating.is_none()
                && let Some(r) = f.set.get("rating").and_then(Value::as_f64).filter(|r| (0.0..=10.0).contains(r))
            {
                m.rating = Some(r);
            }
            fill(&mut m.original_title, f.set.get("titles").and_then(|t| t.get("native")).and_then(Value::as_str).unwrap_or_default());
        }
    }
    if let Ok(det) = app.game_details_of(g.id) {
        fill(&mut m.developer, &det.developer);
        fill(&mut m.publisher, &det.publisher);
        fill(&mut m.series, &det.franchise);
        if m.release_date.is_empty() && !det.released.is_empty() {
            m.release_date = det.released.clone();
        }
        if m.players.is_none() && det.players > 0 && det.players <= 64 {
            m.players = Some(Players { min: 1, max: det.players, ..Default::default() });
        }
        for age in &det.ages {
            if !age.system.is_empty() && !age.value.is_empty() && !m.age_ratings.contains_key(&age.system) && m.age_ratings.len() < 20 {
                m.age_ratings.insert(age.system.clone(), age.value.clone());
            }
        }
    }
    fill(&mut m.title, &g.title);
    // The box art WittyPlay has already downloaded, when the files beside the game had none. Nothing is fetched for
    // this.
    if d.game.as_ref().is_none_or(|g| g.artwork.0.get("boxfront").is_none_or(|p| p.is_empty()))
        && let Ok(Some(r)) = app.game_row(g.id)
        && !r.poster_ref.is_empty()
    {
        for ext in [".jpg", ".png", ".webp"] {
            if let Ok(b) = std::fs::read(app.game_images_dir().join(image_name(&r.poster_ref, ext)))
                && b.len() <= MAX_IMAGE
            {
                let _ = d.set_image("boxfront", &b);
                break;
            }
        }
    }
    let core = game_core_choice(app, g.id);
    if !core.is_empty() {
        let game = d.game.get_or_insert_with(Default::default);
        fill(&mut game.play.get_or_insert_with(Play::default).core, &core);
    }
    d
}

/// What the tests of the `.wittyplay` routes and the scan share: an app over a folder of games, and a fake server.
#[cfg(test)]
pub mod kit {
    use super::*;
    use crate::engine::coretest::test_app;
    use crate::testhost::serve;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use witty::Problem;
    use witty::host::{GetItemParams, HostApi, Item, ItemFile, PictureMade, ReadItemFileParams};
    use witty::web::{HeaderMap, IntoResponse, Response};

    /// A server over a folder of games: an item's files are its own and those named after it, as a scan claims them,
    /// and a module writes there only over what it wrote.
    #[derive(Clone, Default)]
    pub struct Fake {
        /// The pictures put on items: item, kind, size.
        pub images: Arc<Mutex<Vec<(String, String, usize)>>>,
        /// Its Tasks page.
        pub tasks: crate::tasks::tests::Page,
        /// The folder.
        pub dir: PathBuf,
        /// Each item's file.
        pub items: Arc<Mutex<BTreeMap<String, String>>>,
        /// What the module wrote, by item.
        pub ours: Arc<Mutex<BTreeSet<(String, String)>>>,
    }

    impl Fake {
        /// The server's item.
        pub fn item(&self, id: &str) -> Item {
            let name = self.items.lock().unwrap().get(id).cloned();
            let mut it = Item {
                id: id.into(),
                kind: "game".into(),
                module: Some("wittyplay".into()),
                module_kind: Some("game".into()),
                title: "A game".into(),
                library: "1".into(),
                ..Default::default()
            };
            if let Some(name) = name {
                let base = crate::worker::game_base_name(&name);
                it.title = base.clone();
                let mut all: Vec<String> = std::fs::read_dir(&self.dir)
                    .unwrap()
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| *n != name && n.starts_with(&base) && !n.ends_with(".bak"))
                    .collect();
                all.sort();
                all.insert(0, name);
                for (i, n) in all.into_iter().enumerate() {
                    let size = std::fs::metadata(self.dir.join(&n)).unwrap().len() as i64;
                    it.files.push(ItemFile { index: i as i64, name: n.clone(), path: n, size, mime: None, ..Default::default() });
                }
            }
            it
        }
    }

    fn none() -> Problem {
        Problem::new(404, "WM4001", "Not found", "")
    }

    impl HostApi for Fake {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
            match id.parse::<i64>() {
                Ok(n) if (1..100).contains(&n) => Ok(self.item(&id)),
                _ => Err(none()),
            }
        }
        async fn read_item_file(&self, (): (), _: HeaderMap, id: String, _: i64, q: ReadItemFileParams) -> Result<Response, Problem> {
            let p = q.path.unwrap();
            assert!(self.item(&id).files.iter().any(|f| f.path == p), "{p} isn't a file of {id}");
            std::fs::read(self.dir.join(p)).map(IntoResponse::into_response).map_err(|_| none())
        }
        async fn write_beside(&self, (): (), _: HeaderMap, id: String, name: String, data: Vec<u8>) -> Result<(), Problem> {
            let at = self.dir.join(&name);
            let mine = (id, name);
            if at.exists() && !self.ours.lock().unwrap().contains(&mine) {
                return Err(Problem::new(409, "WM4035", "Not the module's file", ""));
            }
            std::fs::write(at, data).unwrap();
            self.ours.lock().unwrap().insert(mine);
            Ok(())
        }
        async fn read_beside(&self, (): (), _: HeaderMap, id: String, name: String) -> Result<Response, Problem> {
            if !self.ours.lock().unwrap().contains(&(id, name.clone())) {
                return Err(none());
            }
            std::fs::read(self.dir.join(name)).map(IntoResponse::into_response).map_err(|_| none())
        }
        async fn delete_beside(&self, (): (), id: String, name: String) -> Result<(), Problem> {
            if !self.ours.lock().unwrap().remove(&(id, name.clone())) {
                return Err(none());
            }
            std::fs::remove_file(self.dir.join(name)).map_err(|_| none())
        }
        async fn create_task(&self, (): (), body: witty::host::TaskNew) -> Result<witty::host::TaskMade, Problem> {
            Ok(self.tasks.make(body))
        }
        async fn patch_task(&self, (): (), id: String, body: witty::host::TaskPatch) -> Result<(), Problem> {
            self.tasks.patch(&id, body);
            Ok(())
        }
        async fn put_item_picture(&self, (): (), _: HeaderMap, id: String, kind: String, data: Vec<u8>) -> Result<PictureMade, Problem> {
            let made = format!("{id}-{kind}");
            self.images.lock().unwrap().push((id, kind, data.len()));
            Ok(PictureMade { id: made })
        }
    }

    /// An app, a folder for games, and a server.
    pub struct Fixture {
        /// The app.
        pub app: Arc<App>,
        /// The client of the fake server.
        pub host: HostClient,
        /// The fake server.
        pub fake: Fake,
        /// The folder the games are in.
        pub games: tempfile::TempDir,
        _data: tempfile::TempDir,
        _server: tempfile::TempDir,
    }

    impl Fixture {
        /// A fresh one.
        pub async fn new() -> Fixture {
            let data = tempfile::tempdir().unwrap();
            let games = tempfile::tempdir().unwrap();
            let app = Arc::new(test_app(data.path()));
            let fake = Fake { dir: games.path().into(), ..Fake::default() };
            let (server, host) = serve(fake.clone()).await;
            Fixture { app, host, fake, games, _data: data, _server: server }
        }

        /// Puts a game file in the folder, and its row where the scan would.
        pub fn game(&self, id: i64, name: &str) -> PathBuf {
            let p = self.games.path().join(name);
            std::fs::write(&p, name.repeat(40)).unwrap();
            self.fake.items.lock().unwrap().insert(id.to_string(), name.into());
            let mut g = crate::gameitem::Game::of(&self.fake.item(&id.to_string())).unwrap();
            g.console = "snes".into();
            self.app.ensure_row(&g).unwrap();
            self.look(id);
            p
        }

        /// What is beside a game now, as a scan finds it.
        pub fn shelf(&self, id: i64) -> Shelf {
            Shelf::of(&self.app, &self.fake.item(&id.to_string())).unwrap()
        }

        /// A scan's look at what is beside a game.
        pub fn look(&self, id: i64) {
            self.shelf(id).note(&self.app);
        }
    }

    /// A small real PNG.
    pub fn png() -> Vec<u8> {
        let mut b = Vec::new();
        let img = image::RgbaImage::from_fn(16, 16, |x, y| {
            if x < 8 && y < 8 { image::Rgba([200, 30, 30, 255]) } else { image::Rgba([255, 255, 255, 255]) }
        });
        img.write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
        b
    }

    /// Writes the `.wittyplay` a game's owner would make for it, with box art and controls.
    pub fn sidecar_for(game: &Path, size: u64, title: &str) {
        let doc = json!({
            "wittyplay": 2,
            "default": {"picture": "case"},
            "game": {"details": {"title": title, "overview": "From the .wittyplay.", "genres": ["Puzzle"]}, "identity": {"size": size}},
            "controls": {"default": {"players": [{"player": 1, "keyboard": {"a": "KeyM"}, "gamepad": {"b": "button:3"}}]}},
        });
        let mut d = Doc::parse_manifest(&serde_json::to_vec(&doc).unwrap()).unwrap();
        d.set_image("boxfront", &png()).unwrap();
        let b = d.encode_archive().unwrap();
        std::fs::write(game.with_extension("wittyplay"), b).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::kit::{Fixture, png, sidecar_for};
    use super::*;
    use crate::api::library::pictures::game_picture_from;

    async fn scanned(f: &Fixture, id: i64, read_nfo: bool) -> Applied {
        apply(&f.app, &f.host, &f.shelf(id), "A title", "snes", read_nfo).await
    }

    /// A scan reads a game's own .wittyplay: details and box art over everything else, its look, and its controls as
    /// the game's defaults. One made for another dump is flagged and not used.
    #[tokio::test]
    async fn scan_reads_a_games_wittyplay() {
        let f = Fixture::new().await;
        let p = f.game(7, "Made Up Quest (USA).sfc");
        sidecar_for(&p, std::fs::metadata(&p).unwrap().len(), "Made Up Quest: Owner's Cut");
        let out = scanned(&f, 7, false).await;
        assert_eq!(out.title.as_deref(), Some("Made Up Quest: Owner's Cut"));
        assert_eq!(out.fields.get("wittyplay.overview"), Some(&json!("From the .wittyplay.")));
        assert!(out.local.contains(&"overview".to_string()) && out.local.contains(&"poster".to_string()), "{:?}", out.local);
        assert!(
            f.fake.images.lock().unwrap().iter().any(|(id, kind, n)| id == "7" && kind == "poster" && *n > 0),
            "the box art is the poster"
        );
        let s = state_of(&f.app, 7).expect("state");
        assert_ne!(s.verdict, Verdict::Other.as_str(), "{s:?}");
        assert_eq!(game_picture_from(&f.app, 7, PICTURE_BY_FILE).unwrap().picture, wittyplay_file::PICTURE_CASE);
        let set = controls(&f.app, 7, "snes").expect("the file's controls");
        let player = set.player(1).expect("player 1");
        assert_eq!(player.keyboard.get("a").map(String::as_str), Some("KeyM"));
        assert_eq!(player.gamepad.get("b").map(String::as_str), Some("button:3"));
        assert!(controls(&f.app, 0, "snes").is_none(), "no game and no server file: nothing");

        // Another dump: its size differs.
        let q = f.game(8, "Other Quest (Europe).sfc");
        sidecar_for(&q, 999_999, "Wrong Dump Title");
        assert!(scanned(&f, 8, false).await.title.is_none(), "a file for another dump was used");
        let s = state_of(&f.app, 8).expect("flagged");
        assert_eq!((s.verdict.as_str(), s.problem.is_empty()), ("other", false), "{s:?}");
        assert!(controls(&f.app, 8, "snes").is_none(), "another dump's controls are not used");

        // A broken one is noted, and the game is described as if it had none.
        let r = f.game(9, "Broken (USA).sfc");
        std::fs::write(r.with_extension("wittyplay"), b"PK\x03\x04garbage").unwrap();
        assert!(scanned(&f, 9, false).await.title.is_none() && state_of(&f.app, 9).is_some_and(|s| !s.problem.is_empty()));
        // And a game with none has nothing noted.
        f.game(10, "Bare (USA).sfc");
        let _ = scanned(&f, 10, false).await;
        assert!(state_of(&f.app, 10).is_none());
    }

    /// The NFO beside a game gives its details in a library whose NFO files are read, under what its .wittyplay says,
    /// and a picture beside it is the owner's either way.
    #[tokio::test]
    async fn scan_reads_the_nfo_beside_a_game() {
        let f = Fixture::new().await;
        let p = f.game(7, "Made Up Quest (USA).sfc");
        std::fs::write(p.with_extension("nfo"), "<game><title>By the NFO</title><plot>A plot.</plot><year>1994</year></game>").unwrap();
        std::fs::write(f.games.path().join("Made Up Quest (USA)-boxart.png"), png()).unwrap();
        let off = scanned(&f, 7, false).await;
        assert!(off.title.is_none() && off.fields.is_empty(), "read with reading off: {off:?}");
        assert_eq!(off.local, ["poster"]);
        let on = scanned(&f, 7, true).await;
        assert_eq!((on.title.as_deref(), on.year), (Some("By the NFO"), Some(1994)));
        assert_eq!(on.fields.get("wittyplay.overview"), Some(&json!("A plot.")));
        sidecar_for(&p, std::fs::metadata(&p).unwrap().len(), "By the .wittyplay");
        let both = scanned(&f, 7, true).await;
        assert_eq!((both.title.as_deref(), both.year), (Some("By the .wittyplay"), Some(1994)));
        assert_eq!(both.fields.get("wittyplay.overview"), Some(&json!("From the .wittyplay.")));
    }

    /// A file is found beside a game by either of its names.
    #[tokio::test]
    async fn a_wittyplay_is_found_by_either_name() {
        let f = Fixture::new().await;
        let g = f.game(7, "Made Up Quest (USA).sfc");
        assert!(f.shelf(7).sidecar(&f.host).await.is_none());
        let put = |n: &str| std::fs::write(g.with_file_name(n), b"{}").unwrap();
        put("Made Up Quest (USA).sfc.wittyplay");
        assert_eq!(f.shelf(7).sidecar_name(), "Made Up Quest (USA).sfc.wittyplay");
        put("Made Up Quest (USA).wittyplay");
        assert_eq!(f.shelf(7).sidecar_name(), "Made Up Quest (USA).wittyplay");
    }
}
