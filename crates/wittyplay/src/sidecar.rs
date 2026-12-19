// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's own `.wittyplay` beside it (Go's api/wittyplay_sidecar.go, with the helpers the editor and the
//! conversion share from api/wittyplay_convert.go): `Made Up Quest (USA).wittyplay`, or
//! `Made Up Quest (USA).sfc.wittyplay`, is read on every scan. Its look is the game's, and, when it was made for
//! this dump or can't tell, its details and pictures are the owner's own and stand over what sources find, its core
//! becomes the game's core when the game has none chosen yet, and its controls are the game's defaults. A file made
//! for another dump is flagged and nothing in it is used but its look.
//!
//! What each scan found is kept in `wittyplay_sidecars`, so the editor and the setup's conversion can say which
//! games have one and which were flagged. Nothing is ever written beside a game here: only an administrator's
//! editor or conversion does that (`api::sidecar`, `api::convert`).
//!
//! A game's path is used as the play group uses it: as a file this module can open.

use crate::api::cores::core_fits_console;
use crate::api::library::image_type;
use crate::api::library::pictures::{PICTURE_BY_FILE, server_pictures, set_game_picture};
use crate::app::App;
use crate::decide::game_core_choice;
use crate::details::image_name;
use crate::gameitem::{Game, path_base};
use crate::worker::{answers_in_order, game_base_name};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use witty::host::HostClient;
use wittyplay_core::consoles::by_id;
use wittyplay_file::{
    ControlSet, Details, Doc, Error, Facts, Identity, Look, MAX_FILE, MAX_IMAGE, MAX_LIST_ITEMS, Play, Players, Problem, VERSION, Verdict,
    compare, hash,
};

/// The largest file whose checksums are worked out for a comparison or an identity.
const HASHED_AT_MOST: i64 = 64 << 20;

/// Says how the files beside a game are named: after the game's name as WittyPlay reads it, which knows a game packed
/// in an archive (Go set `gamefiles.BaseOf` in `init`). `main` calls it once at the start.
pub fn init() {
    wittyplay_gamefiles::set_base_of(|p| game_base_name(path_base(&p.to_string_lossy())));
}

/// One game a conversion or the editor works on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConvertGame {
    /// The item's id.
    pub id: i64,
    /// Its library.
    pub library: i64,
    /// Its console.
    pub console: String,
    /// Its title.
    pub title: String,
    /// Where its file is.
    pub path: PathBuf,
}

/// The game's own `.wittyplay`, if it has one.
pub fn find_sidecar(game_path: &Path) -> Option<PathBuf> {
    let dir = game_path.parent().unwrap_or(Path::new(""));
    let name = game_path.file_name()?.to_string_lossy().into_owned();
    let mut second = game_path.as_os_str().to_owned();
    second.push(wittyplay_file::EXT);
    [dir.join(format!("{}{}", game_base_name(&name), wittyplay_file::EXT)), PathBuf::from(second)]
        .into_iter()
        .find(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
}

/// Reads a `.wittyplay`, refusing anything over the format's limit before reading it.
pub fn read_sidecar(p: &Path) -> Result<Doc, Error> {
    let md = std::fs::symlink_metadata(p)?;
    if !md.is_file() || md.len() > MAX_FILE as u64 {
        return Err(Error::TooBig);
    }
    Doc::parse(&std::fs::read(p)?)
}

/// Every problem an error holds, or the error as the one problem.
pub fn problems_of(e: &Error) -> Vec<Problem> {
    match e {
        Error::Problems(p) => p.clone(),
        other => vec![Problem { where_: String::new(), what: other.to_string() }],
    }
}

/// Writes a `.wittyplay` through a temporary file beside it.
pub fn write_sidecar_file(p: &Path, b: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let dir = p.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".wittyplay-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|e| format!("the game's folder can't be written to: {e}"))?;
    tmp.write_all(b).map_err(|e| e.to_string())?;
    tmp.persist(p).map_err(|e| e.error.to_string())?;
    Ok(())
}

/// This module's version.
pub fn module_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// What is known of a game's file, to compare with a `.wittyplay`'s identity: its size and the CRC32s the scan worked
/// out, and an MD5 or SHA-1 worked out now for a file small enough when the identity gives only those.
pub fn game_facts(app: &App, item: i64, game_path: &Path, id: Option<&Identity>) -> Facts {
    let mut f = Facts { name: game_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), ..Facts::default() };
    if let Ok(md) = std::fs::metadata(game_path) {
        f.size = md.len() as i64;
    }
    if let Ok(Some(r)) = app.game_row(item) {
        f.more_crc32 = r.crcs.iter().chain(&r.alt_crcs).map(|c| format!("{c:08x}")).collect();
    }
    let Some(id) = id else { return f };
    if !id.crc32.is_empty() && !f.more_crc32.is_empty() {
        return f;
    }
    let want = id.wanted();
    if !want.is_empty()
        && f.size <= HASHED_AT_MOST
        && let Ok(h) = hash(game_path, &want)
    {
        (f.crc32, f.md5, f.sha1) = (h.crc32, h.md5, h.sha1);
    }
    f
}

/// How a `.wittyplay` compares with its game.
pub fn verdict_of(app: &App, d: &Doc, item: i64, game_path: &Path) -> Verdict {
    match &d.game {
        Some(g) => compare(g.identity.as_ref(), &game_facts(app, item, game_path, g.identity.as_ref())),
        None => Verdict::Unknown,
    }
}

/// One row of `wittyplay_sidecars`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SidecarState {
    /// The file.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// `same`, `other`, `unknown`; empty when the file couldn't be read.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub verdict: String,
    /// Why the file isn't used.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem: String,
}

/// Keeps what a scan or a save found of a game's `.wittyplay`, or forgets it.
pub fn set_state(app: &App, item: i64, s: Option<&SidecarState>) {
    let Ok(db) = app.db() else { return };
    let c = db.lock();
    let _ = match s {
        None => c.execute("DELETE FROM wittyplay_sidecars WHERE item_id = ?", [item]),
        Some(s) => c.execute(
            "INSERT INTO wittyplay_sidecars(item_id, path, verdict, problem, at) VALUES(?,?,?,?,?)
             ON CONFLICT(item_id) DO UPDATE SET path = excluded.path, verdict = excluded.verdict, problem = excluded.problem, at = excluded.at",
            params![item, s.path, s.verdict, s.problem, crate::worker::unix_now()],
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
}

fn first_of(v: &[&str]) -> String {
    v.iter().find(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_default()
}

/// Reads a game's own `.wittyplay` during a scan: its look always, and the rest when it is for this dump. Read only,
/// never written. `console` is the game's console.
pub async fn apply(app: &App, host: &HostClient, game: &Game, console: &str) -> Applied {
    let mut out = Applied::default();
    let path = Path::new(game.path());
    let Some(p) = find_sidecar(path) else {
        let _ = set_game_picture(app, game.id, PICTURE_BY_FILE, Look::default());
        set_state(app, game.id, None);
        return out;
    };
    let d = match read_sidecar(&p) {
        Ok(d) => d,
        Err(e) => {
            let _ = set_game_picture(app, game.id, PICTURE_BY_FILE, Look::default());
            set_state(
                app,
                game.id,
                Some(&SidecarState { path: p.to_string_lossy().into_owned(), problem: e.to_string(), ..Default::default() }),
            );
            tracing::info!(cat = "games", item = game.id, err = %e, "a .wittyplay beside a game can't be used");
            return out;
        }
    };
    let file = path_base(game.path());
    let _ = set_game_picture(app, game.id, PICTURE_BY_FILE, d.for_game(0, console, file, &game.title));
    let here = p.to_string_lossy().into_owned();
    let Some(about) = d.localize("") else {
        set_state(app, game.id, Some(&SidecarState { path: here, verdict: Verdict::Unknown.as_str().into(), ..Default::default() }));
        return out;
    };
    let v = verdict_of(app, &d, game.id, path);
    let mut st = SidecarState { path: here, verdict: v.as_str().into(), ..Default::default() };
    if v == Verdict::Other {
        st.problem = "made for another dump of this game (its size or checksum differs): not used".into();
        set_state(app, game.id, Some(&st));
        return out;
    }
    set_state(app, game.id, Some(&st));
    if let Some(m) = &about.details {
        let put = |name: &str, v: Value, out: &mut Applied| {
            out.fields.insert(format!("wittyplay.{name}"), v);
            out.local.push(name.to_string());
        };
        if !m.title.is_empty() {
            out.title = Some(m.title.clone());
            out.local.push("title".into());
        }
        if !m.overview.is_empty() {
            put("overview", json!(m.overview), &mut out);
        }
        if let Some(y) = m.year {
            out.year = Some(y);
            out.local.push("year".into());
        }
        if !m.genres.is_empty() {
            put("genres", json!(m.genres), &mut out);
        }
        if let Some(r) = m.rating {
            put("rating", json!(r), &mut out);
        }
        let studio = first_of(&[&m.developer, &m.publisher]);
        if !studio.is_empty() {
            put("studio", json!(studio), &mut out);
        }
        if let Some(r) = ["ESRB", "PEGI", "CERO", "USK", "ACB"].iter().find_map(|b| m.age_ratings.get(*b).filter(|r| !r.is_empty())) {
            put("contentRating", json!(r), &mut out);
        }
        if !m.original_title.is_empty() {
            put("titles", json!({"native": m.original_title, "english": ""}), &mut out);
        }
    }
    for (role, kind) in [("boxfront", "poster"), ("fanart", "backdrop")] {
        let name = about.artwork.first(role);
        if let Some(b) = d.files.get(name).filter(|_| !name.is_empty())
            && host.put_item_picture(&game.id.to_string(), kind, image_type(b).unwrap_or("image/jpeg"), b.clone()).await.is_ok()
        {
            out.local.push(kind.into());
        }
    }
    if let Some(pl) = &about.play
        && !pl.core.is_empty()
        && game_core_choice(app, game.id).is_empty()
        && let Some(c) = by_id(console)
        && core_fits_console(app, &c, &pl.core)
        && let Ok(db) = app.db()
    {
        let _ = db.lock().execute(
            "INSERT INTO game_core_choice(item_id, core_id) VALUES(?,?) ON CONFLICT(item_id) DO NOTHING",
            params![game.id, pl.core],
        );
    }
    out
}

/// The controls a game's own `.wittyplay` gives it on its console, with the server's own `.wittyplay`'s under them.
/// `None` when neither gives any. `game_id` 0 asks for the server's alone.
pub async fn controls(app: &App, game_id: i64, console: &str) -> Option<ControlSet> {
    let mut set: Option<ControlSet> = server_pictures(app).controls.map(|c| c.for_console(console));
    if game_id > 0
        && let Ok(Some(r)) = app.game_row(game_id)
        && !r.path.is_empty()
        && state_of(app, game_id).is_none_or(|s| s.verdict != Verdict::Other.as_str())
        && let Some(p) = find_sidecar(Path::new(&r.path))
        && let Ok(d) = read_sidecar(&p)
        && let Some(c) = &d.controls
    {
        set = Some(c.for_console(console).over(&set.unwrap_or_default()));
    }
    set
}

fn fill(dst: &mut String, v: &str) {
    if dst.is_empty() {
        *dst = v.trim().to_string();
    }
}

/// A game's identity: its name and size, and checksums, worked out for a file small enough or taken from the scan's
/// CRC32.
pub fn identity_for(app: &App, g: &ConvertGame, have: Option<&Identity>) -> Identity {
    let name = g.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut id = have.cloned().unwrap_or_default();
    id.file_name = name;
    if let Ok(md) = std::fs::metadata(&g.path) {
        id.size = md.len() as i64;
        if id.size <= HASHED_AT_MOST
            && let Ok(h) = hash(&g.path, &["crc32", "md5", "sha1"])
        {
            (id.crc32, id.md5, id.sha1) = (h.crc32, h.md5, h.sha1);
            return id;
        }
    }
    if let Ok(Some(r)) = app.game_row(g.id)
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

/// Renames a file that is no longer needed to `<name>.bak` (`<name>.bak2` and on when that is taken). Nothing is
/// deleted.
pub fn retire_file(p: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(p).is_err() {
        return Ok(()); // gone already
    }
    let with = |s: &str| {
        let mut o = p.as_os_str().to_owned();
        o.push(s);
        PathBuf::from(o)
    };
    let mut to = with(".bak");
    let mut n = 2;
    while std::fs::symlink_metadata(&to).is_ok() {
        if n > 99 {
            return Err(format!("{}: too many old copies already", path_base(&p.to_string_lossy())));
        }
        to = with(&format!(".bak{n}"));
        n += 1;
    }
    std::fs::rename(p, &to).map_err(|e| format!("{} couldn't be renamed: {e}", path_base(&p.to_string_lossy())))
}

/// What the tests of the `.wittyplay` routes and the scan share: an app over a folder of games, and a fake server.
#[cfg(test)]
pub mod kit {
    use super::*;
    use crate::engine::coretest::test_app;
    use crate::testhost::serve;
    use std::sync::{Arc, Mutex};
    use witty::Problem;
    use witty::host::{GetItemParams, HostApi, Item, PictureMade};
    use witty::web::HeaderMap;

    /// A server that knows games 1 to 99 and keeps the pictures it is given.
    #[derive(Clone, Default)]
    pub struct Fake {
        /// The pictures put on items: item, kind, size.
        pub images: Arc<Mutex<Vec<(String, String, usize)>>>,
    }

    impl HostApi for Fake {
        type Ctx = ();
        async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
            match id.parse::<i64>() {
                Ok(n) if (1..100).contains(&n) => {
                    Ok(Item { id, kind: "game".into(), title: "A game".into(), library: "1".into(), ..Default::default() })
                }
                _ => Err(Problem::new(404, "WM404", "no", "")),
            }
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
            init();
            let data = tempfile::tempdir().unwrap();
            let app = Arc::new(test_app(data.path()));
            let fake = Fake::default();
            let (server, host) = serve(fake.clone()).await;
            Fixture { app, host, fake, games: tempfile::tempdir().unwrap(), _data: data, _server: server }
        }

        /// Puts a game file in the folder, and its row where the scan would.
        pub fn game(&self, id: i64, name: &str) -> PathBuf {
            let p = self.games.path().join(name);
            std::fs::write(&p, name.repeat(40)).unwrap();
            let g = Game {
                id,
                library: 1,
                console: "snes".into(),
                title: crate::worker::game_base_name(name),
                files: vec![p.to_string_lossy().into_owned()],
            };
            self.app.ensure_row(&g).unwrap();
            p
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
    use super::kit::{Fixture, sidecar_for};
    use super::*;
    use crate::api::library::pictures::game_picture_from;

    fn game_of(id: i64, p: &Path, console: &str, title: &str) -> Game {
        Game { id, library: 1, console: console.into(), title: title.into(), files: vec![p.to_string_lossy().into_owned()] }
    }

    /// A scan reads a game's own .wittyplay: details and box art over everything else, its look, and its controls as
    /// the game's defaults. One made for another dump is flagged and not used (Go TestScanReadsAGamesWittyplay).
    #[tokio::test]
    async fn scan_reads_a_games_wittyplay() {
        let f = Fixture::new().await;
        let p = f.game(7, "Made Up Quest (USA).sfc");
        sidecar_for(&p, std::fs::metadata(&p).unwrap().len(), "Made Up Quest: Owner's Cut");
        let out = apply(&f.app, &f.host, &game_of(7, &p, "snes", "Made Up Quest"), "snes").await;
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
        let set = controls(&f.app, 7, "snes").await.expect("the file's controls");
        let player = set.player(1).expect("player 1");
        assert_eq!(player.keyboard.get("a").map(String::as_str), Some("KeyM"));
        assert_eq!(player.gamepad.get("b").map(String::as_str), Some("button:3"));
        assert!(controls(&f.app, 0, "snes").await.is_none(), "no game and no server file: nothing");

        // Another dump: its size differs.
        let q = f.game(8, "Other Quest (Europe).sfc");
        sidecar_for(&q, 999_999, "Wrong Dump Title");
        let out = apply(&f.app, &f.host, &game_of(8, &q, "snes", "Other Quest"), "snes").await;
        assert!(out.title.is_none(), "a file for another dump was used");
        let s = state_of(&f.app, 8).expect("flagged");
        assert_eq!((s.verdict.as_str(), s.problem.is_empty()), ("other", false), "{s:?}");
        assert!(controls(&f.app, 8, "snes").await.is_none(), "another dump's controls are not used");

        // A broken one is noted, and the game is described as if it had none.
        let r = f.game(9, "Broken (USA).sfc");
        std::fs::write(r.with_extension("wittyplay"), b"PK\x03\x04garbage").unwrap();
        let out = apply(&f.app, &f.host, &game_of(9, &r, "snes", "Broken"), "snes").await;
        assert!(out.title.is_none() && state_of(&f.app, 9).is_some_and(|s| !s.problem.is_empty()));
        // And a game with none has nothing noted.
        let n = f.game(10, "Bare (USA).sfc");
        let _ = apply(&f.app, &f.host, &game_of(10, &n, "snes", "Bare"), "snes").await;
        assert!(state_of(&f.app, 10).is_none());
    }

    /// A file is found beside a game by either of its names, never through a link (Go findSidecar).
    #[test]
    fn a_wittyplay_is_found_by_either_name() {
        init();
        let d = tempfile::tempdir().unwrap();
        let g = d.path().join("Made Up Quest (USA).sfc");
        std::fs::write(&g, b"x").unwrap();
        assert!(find_sidecar(&g).is_none());
        std::fs::write(d.path().join("Made Up Quest (USA).sfc.wittyplay"), b"{}").unwrap();
        assert_eq!(find_sidecar(&g).unwrap().file_name().unwrap(), "Made Up Quest (USA).sfc.wittyplay");
        std::fs::write(d.path().join("Made Up Quest (USA).wittyplay"), b"{}").unwrap();
        assert_eq!(find_sidecar(&g).unwrap().file_name().unwrap(), "Made Up Quest (USA).wittyplay");
    }
}
