// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the server asks when it scans a games library: which files of a folder are games, which files
//! belong to each, and what each game is.
//!
//! A folder's files come together, with their checksums. What a file is, is decided by its contents
//! (`wittyplay-scan`), read through the server a piece at a time and only when the file is new or has
//! changed. A game's item gets its tracks, and the files beside it that are about it (its
//! `.wittyplay`, NFO, pictures and controls), which is what lets them be read later. A BIOS folder's
//! files are looked through for firmware on the way (`bios`).
//!
//! The server waits 20 seconds for a folder. Reading stops well before: what's left goes by its name
//! and is read at the next scan.

use crate::app::App;
use crate::beside::{self, Shelf, body_of};
use crate::details::Enqueued;
use crate::gameitem::{FIELD_CONSOLE, GAME_KIND, Game, path_base};
use crate::scans::LIBRARY_KIND;
use crate::worker::{game_base_name, game_title_of};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use witty::host::{HostClient, ReadScanFileParams};
use witty::module::{Artwork, Describe, Described, Identified, IdentifiedBatch, Identify, IdentifyBatch};
use witty::web::HeaderMap;
use witty::{Cx, Problem};
use crate::api::library::console_choice::console_of;
use wittyplay_archive::in_library;
use wittyplay_gamefiles::{Beside, GAMELIST, MAX_GAMELIST, Names};
use wittyplay_scan::{MOST_FILES, PIECE, Scan, ScanFile, ScanLibrary, Source, store};

/// The id of the scan's console facet in witty.json: the key `scanDescribe` fills in.
const FACET_CONSOLE: &str = "console";
/// How long a folder may take, of the 20 seconds the server waits.
const BUDGET: Duration = Duration::from_secs(14);
/// The biggest picture the server takes in with a game.
const MOST_ARTWORK: i64 = 2 << 20;
/// The most files an item may have besides its own.
const MOST_FILES_OF_ONE: usize = 64;

/// One library's scan: the engine, and what goes for the whole of it.
struct LibraryScan {
    /// `None` once it has ended.
    scan: Option<Scan>,
    read_nfo: bool,
    /// Folders whose gamelist.xml was among the files sent.
    lists: HashSet<String>,
}

/// The scans going on, by library.
#[derive(Default)]
pub struct ScanHooks {
    open: Mutex<HashMap<i64, Arc<Mutex<LibraryScan>>>>,
    /// Libraries whose scan someone stopped from WittyPlay.
    stopped: Mutex<HashSet<i64>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder's files, read through the server.
pub struct HostFiles {
    host: HostClient,
    rt: Handle,
    library: String,
    until: Instant,
}

impl HostFiles {
    async fn piece(&self, path: &str, from: u64, len: usize) -> io::Result<(Vec<u8>, Option<i64>)> {
        let range = format!("bytes={from}-{}", from + len as u64 - 1);
        let q = ReadScanFileParams { library: self.library.clone(), path: path.into(), range };
        let r = match self.host.read_scan_file(&q, HeaderMap::new()).await {
            Ok(r) => r,
            Err(p) if p.status == 416 => return Ok((Vec::new(), None)),
            Err(p) if p.status == 404 => return Err(io::ErrorKind::NotFound.into()),
            Err(p) => return Err(io::Error::other(p.to_string())),
        };
        let all = r.headers().get("content-range").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit('/').next()?.parse().ok());
        let b = body_of(r, len).await.map_err(io::Error::other)?.ok_or_else(|| io::Error::other("more came than was asked for"))?;
        Ok((b, all))
    }

    fn ask(&self, path: &str, from: u64, len: usize) -> io::Result<(Vec<u8>, Option<i64>)> {
        let left = self.time_left();
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.rt
            .block_on(async { tokio::time::timeout(left, self.piece(path, from, len)).await })
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
    }

    /// Reads a whole file.
    pub fn whole(&self, path: &str, size: i64) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        loop {
            let (b, _) = self.ask(path, out.len() as u64, PIECE)?;
            if b.is_empty() {
                return Ok(out);
            }
            out.extend_from_slice(&b);
            if out.len() as i64 >= size {
                return Ok(out);
            }
        }
    }
}

impl Source for HostFiles {
    fn read_at(&self, path: &str, buf: &mut [u8], off: u64) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let (b, _) = self.ask(path, off, buf.len().min(PIECE))?;
        buf[..b.len()].copy_from_slice(&b);
        Ok(b.len())
    }

    fn size(&self, path: &str) -> Option<i64> {
        self.ask(path, 0, 1).ok()?.1
    }

    fn time_left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }
}

/// A module's work that waits on the server, on a thread that may wait.
async fn aside<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Problem> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Problem::new(500, "PLAY500", "a scan stopped", e.to_string()))
}

/// What the server says of a library that a scan goes by: the name of its folder, when it has one
/// folder, and whether NFO files are read.
/// These only help: when the server can't say, a scan goes by the files alone.
async fn library_of(host: &HostClient, id: &str) -> (String, bool) {
    let l = match host.list_libraries().await {
        Ok(all) => all.libraries.into_iter().find(|l| l.id == id).unwrap_or_default(),
        Err(e) => {
            tracing::warn!(cat = "games", library = id, err = %e, "the server didn't say how a library is set up; its games are found without that");
            return (String::new(), false);
        }
    };
    let home = match l.paths.as_slice() {
        [one] => path_base(one.trim_end_matches(['/', '\\'])).to_string(),
        _ => String::new(),
    };
    (home, l.read_nfo)
}

/// Says which files of a folder are games.
pub async fn identify_batch(app: Arc<App>, host: &HostClient, b: IdentifyBatch) -> Result<IdentifiedBatch, Problem> {
    let nothing = IdentifiedBatch { results: vec![Identified::default(); b.files.len()] };
    let Ok(library) = b.library.parse::<i64>() else { return Ok(nothing) };
    if b.kind != LIBRARY_KIND {
        return Ok(nothing);
    }
    let until = Instant::now() + BUDGET;
    let at = lock(&app.hooks.open).get(&library).cloned();
    let at = match at {
        Some(at) => at,
        None => {
            let (home, read_nfo) = library_of(host, &b.library).await;
            let db = app.db().map_err(|e| Problem::new(503, "PLAY503", "WittyPlay can't keep a scan", e.message))?;
            let scan = Scan::new(Some(db), ScanLibrary { id: library, console: console_of(&app, library), home });
            let new = Arc::new(Mutex::new(LibraryScan { scan: Some(scan), read_nfo, lists: HashSet::new() }));
            lock(&app.hooks.open).entry(library).or_insert(new).clone()
        }
    };
    let files = HostFiles { host: host.clone(), rt: Handle::current(), library: b.library.clone(), until };
    aside(move || identify_folder(&app, &mut lock(&at), &files, library, &b)).await?
}

fn identify_folder(
    app: &App,
    at: &mut LibraryScan,
    source: &HostFiles,
    library: i64,
    b: &IdentifyBatch,
) -> Result<IdentifiedBatch, Problem> {
    let folder = b.folder.replace('\\', "/").trim_matches('/').to_string();
    let files: Vec<ScanFile> = b
        .files
        .iter()
        .map(|f| ScanFile {
            path: f.path.clone(),
            size: f.size.unwrap_or(0),
            mtime: f.modified.map_or(0, |t| t.as_second()),
            crc: f.hashes.as_ref().and_then(|h| u32::from_str_radix(h.crc32.as_deref()?, 16).ok()).unwrap_or(0),
        })
        .collect();
    let mut results = vec![Identified::default(); files.len()];
    if crate::bios::is_bios_folder(&folder) {
        app.bios_in_folder(source, library, &files);
        return Ok(IdentifiedBatch { results });
    }
    let Some(scan) = at.scan.as_mut() else { return Ok(IdentifiedBatch { results }) };
    // Which version of a game comes first goes by the library's own order of regions.
    let claims = in_library(library, || scan.folder(source, &folder, &files))
        .map_err(|e| Problem::new(500, "PLAY500", "WittyPlay couldn't look through a folder", e.to_string()))?;

    let names: Vec<&str> = files.iter().map(|f| path_base(&f.path)).collect();
    let sizes: HashMap<&str, i64> = names.iter().zip(&files).map(|(n, f)| (*n, f.size)).collect();
    if let Some(f) = files.iter().find(|f| path_base(&f.path).eq_ignore_ascii_case(GAMELIST)) {
        at.lists.insert(folder.clone());
        let stamp = format!("{}:{}", f.size, f.mtime);
        if f.size <= MAX_GAMELIST as i64
            && !beside::gamelist_kept(app, library, &folder, &stamp)
            && let Ok(xml) = source.whole(&f.path, f.size)
            && let Err(e) = beside::keep_gamelist(app, library, &folder, &stamp, &xml)
        {
            tracing::warn!(cat = "games", err = %e.message, "a gamelist.xml couldn't be kept");
        }
    } else if files.len() < MOST_FILES && !at.lists.contains(&folder) {
        let _ = beside::drop_gamelist(app, library, &folder);
    }

    let here = Names::new(names.iter().copied());
    let mut consoles = Vec::new();
    for (i, claim) in claims.into_iter().enumerate() {
        let Some(c) = claim else { continue };
        let name = names[i];
        let entry = beside::entry_at(app, library, &files[i].path);
        let about = Beside::of(&here, name, &game_base_name(name), entry.as_deref());
        // The server takes no picture over its limit, so the first it will take is the one to name.
        let art = |role: &str| {
            let fits = |n: &&(String, String)| n.0 == role && sizes.get(n.1.as_str()).is_some_and(|s| *s <= MOST_ARTWORK);
            about.pictures.iter().find(fits).map(|(_, n)| n.clone())
        };
        let artwork = Artwork {
            poster: art("boxfront"),
            backdrop: art("fanart"),
            logo: art("logo"),
            thumbnail: art("titlescreen").or_else(|| art("screenshot")),
        };
        // A disc of many tracks leaves room for what is beside the game.
        let mut own: Vec<String> = about.names().map(|n| if folder.is_empty() { n.into() } else { format!("{folder}/{n}") }).collect();
        own.truncate(MOST_FILES_OF_ONE.saturating_sub(c.parts.len()).max(4));
        let mut all = c.parts;
        all.truncate(MOST_FILES_OF_ONE - own.len());
        all.extend(own);
        results[i] = Identified {
            claim: true,
            kind: Some(GAME_KIND.into()),
            module_kind: Some(GAME_KIND.into()),
            title: (!c.title.is_empty()).then_some(c.title),
            group: c.group,
            files: all,
            artwork: (artwork != Artwork::default()).then_some(artwork),
            ..Default::default()
        };
        consoles.push(c.console);
    }
    app.scans.note_games(&b.library, consoles.iter().map(String::as_str));
    Ok(IdentifiedBatch { results })
}

impl ScanHooks {
    /// Someone stopped a library's scan, so what it didn't send may still be there.
    pub fn stopping(&self, library: i64) {
        lock(&self.stopped).insert(library);
    }

    /// Whether a scan is going on.
    pub fn busy(&self) -> bool {
        !lock(&self.open).is_empty()
    }
}

/// `library.scan.finished`: the scan's games are put together. Says whether it was a games library's.
pub async fn finish(app: &Arc<App>, data: &serde_json::Value) -> bool {
    let Some(library) = data.get("library").and_then(|v| v.as_str()).and_then(|v| v.parse::<i64>().ok()) else { return false };
    let stopped = lock(&app.hooks.stopped).remove(&library);
    let Some(at) = lock(&app.hooks.open).remove(&library) else { return false };
    let done = aside(move || {
        let scan = lock(&at).scan.take();
        scan.map(|s| in_library(library, || s.finish(!stopped)))
    });
    match done.await {
        Ok(Some(Ok(games))) => tracing::info!(cat = "games", library, games, "a games library was scanned"),
        Ok(None) => {}
        Ok(Some(Err(e))) => tracing::warn!(cat = "games", library, err = %e, "a scan's games couldn't be put together"),
        Err(e) => tracing::warn!(cat = "games", library, err = %e, "a scan's games couldn't be put together"),
    }
    true
}

/// What a game is, by what the scan read of it and what is beside it, and queued to be found out about.
pub async fn describe(app: &App, host: &HostClient, d: &Describe) -> Result<Described, Problem> {
    let it = host.get_item(&d.item, &witty::host::GetItemParams { detail: Some(true), ..Default::default() }).await?;
    let mut out = Described::default();
    // The facet's id is the key the host files it under (as `wittyplay.console` on the item); "" when it isn't known.
    out.fields.insert(FACET_CONSOLE.into(), json!(""));
    let Some(game) = Game::of(&it) else { return Ok(out) };
    let db = app.db().map_err(|e| Problem::new(503, "PLAY503", "WittyPlay can't keep a game", e.message))?;
    let files: Vec<(String, i64)> = it.files.iter().map(|f| (f.path.clone(), f.size)).collect();
    let path = store::match_item(&db, game.library, game.id, &files).ok().flatten().unwrap_or_else(|| game.path().to_string());
    let console = store::console_at(&db, game.library, &path);
    out.fields.insert(FACET_CONSOLE.into(), json!(console));
    // Under its whole name too: a host that files a field as it is given hands out only names of a module.
    if !console.is_empty() {
        out.fields.insert(FIELD_CONSOLE.into(), json!(console));
    }
    // What the owner's own files give the item, which the sources then leave alone.
    let mut local = vec![];
    if let Some(shelf) = Shelf::of(app, &it) {
        shelf.note(app);
        let open = lock(&app.hooks.open).get(&game.library).cloned();
        let known = open.and_then(|at| at.try_lock().ok().map(|s| s.read_nfo));
        let read_nfo = match known {
            Some(on) => on,
            None => library_of(host, &d.library).await.1,
        };
        let a = crate::sidecar::apply(app, host, &shelf, &game.title, &console, read_nfo).await;
        if let Some(age) = a.age {
            crate::worker::give_age(host, &d.item, age).await?;
        }
        out.title = a.title;
        out.year = a.year;
        out.fields.extend(a.fields);
        local = a.local;
    }
    let edited =
        ["title", "overview", "year"].iter().filter(|f| it.fields.contains_key(&format!("wittyplay.{f}"))).map(|f| f.to_string()).collect();
    let row = crate::details::GameRow { path: path.clone(), title: game.title.clone(), ..Default::default() };
    let e = Enqueued {
        item_id: game.id,
        library_id: game.library,
        console: console.clone(),
        title: game_title_of(&row).0,
        files: game.files.clone(),
        local,
        edited,
    };
    if app.enqueue_game(&e).is_ok() {
        if let Some(v) = store::verdict(&db, game.library, &path) {
            let _ = app.note_game_file(game.id, &v);
        }
        if let Some(w) = app.worker() {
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
    if !console.is_empty() {
        now.fields.insert(FIELD_CONSOLE.into(), json!(console));
    }
    crate::gameindex::note_item(app, &now);
    Ok(out)
}

/// The module's handler for the server's describe call.
pub async fn on_describe(app: Arc<App>, cx: Cx, d: Describe) -> Result<Described, Problem> {
    describe(&app, cx.host_as_module(), &d).await
}

/// The module's handler for a folder of files.
pub async fn on_batch(app: Arc<App>, cx: Cx, b: IdentifyBatch) -> Result<IdentifiedBatch, Problem> {
    let host = cx.host_as_module().clone();
    identify_batch(app, &host, b).await
}

/// The module's handler for one file, from a server that doesn't send a folder at once: judged by what is in it, as
/// a folder of its own. A disc whose tracks come one by one isn't put together; that takes the folder.
pub async fn on_file(app: Arc<App>, cx: Cx, f: Identify) -> Result<Identified, Problem> {
    let host = cx.host_as_module().clone();
    identify_file(app, &host, f).await
}

async fn identify_file(app: Arc<App>, host: &HostClient, f: Identify) -> Result<Identified, Problem> {
    let folder = f.path.replace('\\', "/").rsplit_once('/').map_or(String::new(), |(d, _)| d.to_string());
    let b = IdentifyBatch { library: f.library.clone(), kind: f.kind.clone(), folder, files: vec![f] };
    Ok(identify_batch(app, host, b).await?.results.pop().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::coretest::test_app;
    use crate::sidecar::kit::png;
    use crate::testhost::serve;
    use std::path::{Path, PathBuf};
    use witty::host::{GetItemParams, HostApi, Item, ItemFile, Libraries, Library, ReadItemFileParams};
    use witty::module::Hashes;
    use witty::web::{IntoResponse, Response, StatusCode};
    use wittyplay_gameid::fixture;

    /// A server scanning a folder.
    #[derive(Clone)]
    struct Folder {
        root: PathBuf,
        read_nfo: bool,
        items: Arc<Mutex<HashMap<String, Item>>>,
        /// How many pieces were read.
        reads: Arc<Mutex<usize>>,
    }

    fn missing() -> Problem {
        Problem::new(404, "WM4001", "Not found", "")
    }

    impl HostApi for Folder {
        type Ctx = ();
        async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
            let l = Library { id: "1".into(), kind: LIBRARY_KIND.into(), read_nfo: self.read_nfo, ..Default::default() };
            Ok(Libraries { libraries: vec![l] })
        }
        async fn read_scan_file(&self, (): (), _: HeaderMap, q: ReadScanFileParams) -> Result<Response, Problem> {
            *lock(&self.reads) += 1;
            let b = std::fs::read(self.root.join(&q.path)).map_err(|_| missing())?;
            let (from, to) = q.range.strip_prefix("bytes=").and_then(|r| r.split_once('-')).unwrap();
            let (from, to): (usize, usize) = (from.parse().unwrap(), to.parse().unwrap());
            assert!(to - from < 1 << 20, "{} bytes in one piece", to - from + 1);
            if from >= b.len() {
                return Err(Problem::new(416, "WM4016", "Past the end", ""));
            }
            let to = to.min(b.len() - 1);
            let range = [("content-range", format!("bytes {from}-{to}/{}", b.len()))];
            Ok((StatusCode::PARTIAL_CONTENT, range, b[from..=to].to_vec()).into_response())
        }
        async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
            lock(&self.items).get(&id).cloned().ok_or_else(missing)
        }
        async fn read_item_file(&self, (): (), _: HeaderMap, id: String, _: i64, q: ReadItemFileParams) -> Result<Response, Problem> {
            let it = lock(&self.items).get(&id).cloned().ok_or_else(missing)?;
            let f = it.files.iter().find(|f| Some(&f.path) == q.path.as_ref()).ok_or_else(missing)?;
            // The item's folder is where its scan found it, which the title stands for here.
            std::fs::read(self.root.join(&it.title).join(&f.path)).map(IntoResponse::into_response).map_err(|_| missing())
        }
    }

    struct Fixture {
        app: Arc<App>,
        host: HostClient,
        server: Folder,
        _keep: [tempfile::TempDir; 3],
    }

    async fn fixture(read_nfo: bool) -> Fixture {
        let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let app = Arc::new(test_app(data.path()));
        let server = Folder { root: root.path().into(), read_nfo, items: Arc::default(), reads: Arc::default() };
        let (socket, host) = serve(server.clone()).await;
        Fixture { app, host, server, _keep: [data, root, socket] }
    }

    impl Fixture {
        fn put(&self, rel: &str, b: &[u8]) {
            let p = self.server.root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }

        /// Sends a folder as the server does.
        async fn send(&self, folder: &str) -> HashMap<String, Identified> {
            let mut files: Vec<_> =
                std::fs::read_dir(self.server.root.join(folder)).unwrap().flatten().filter(|e| e.path().is_file()).collect();
            files.sort_by_key(|e| e.file_name());
            let path = |p: &Path| p.strip_prefix(&self.server.root).unwrap().to_string_lossy().replace('\\', "/");
            let files: Vec<Identify> = files
                .iter()
                .map(|e| {
                    let b = std::fs::read(e.path()).unwrap();
                    Identify {
                        library: "1".into(),
                        kind: LIBRARY_KIND.into(),
                        path: path(&e.path()),
                        size: Some(b.len() as i64),
                        hashes: Some(Hashes { crc32: Some(format!("{:08x}", crc32fast::hash(&b))), ..Default::default() }),
                        ..Default::default()
                    }
                })
                .collect();
            let names: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
            let b = IdentifyBatch { library: "1".into(), kind: LIBRARY_KIND.into(), folder: folder.into(), files };
            let got = identify_batch(self.app.clone(), &self.host, b).await.unwrap().results;
            assert_eq!(got.len(), names.len());
            names.into_iter().zip(got).filter(|(_, r)| r.claim).collect()
        }

        /// Makes the item a claim is, as the server does, and asks what it is.
        async fn describe(&self, id: i64, path: &str, r: &Identified) -> Described {
            let folder = path.rsplit_once('/').map_or("", |(d, _)| d);
            let mut it = Item {
                id: id.to_string(),
                kind: GAME_KIND.into(),
                module: Some("wittyplay".into()),
                module_kind: Some(GAME_KIND.into()),
                library: "1".into(),
                title: folder.into(),
                ..Default::default()
            };
            for (i, p) in std::iter::once(path).chain(r.files.iter().map(String::as_str)).enumerate() {
                let size = std::fs::metadata(self.server.root.join(p)).unwrap().len() as i64;
                let name = path_base(p).to_string();
                it.files.push(ItemFile { index: i as i64, path: name.clone(), name, size, mime: None, ..Default::default() });
            }
            lock(&self.server.items).insert(it.id.clone(), it);
            let d =
                Describe { item: id.to_string(), library: "1".into(), kind: LIBRARY_KIND.into(), path: path.into(), ..Default::default() };
            describe(&self.app, &self.host, &d).await.unwrap()
        }

        async fn finish(&self) {
            finish(&self.app, &json!({"library": "1"})).await;
        }
    }

    /// The facet is always answered, empty for something that isn't a game: the server asks for every one declared.
    #[tokio::test]
    async fn an_item_that_is_no_game_still_has_the_facet() {
        let f = fixture(false).await;
        let it = Item { id: "9".into(), kind: "movie".into(), library: "1".into(), ..Default::default() };
        lock(&f.server.items).insert(it.id.clone(), it);
        let d = Describe { item: "9".into(), library: "1".into(), kind: LIBRARY_KIND.into(), path: "a.txt".into(), ..Default::default() };
        let said = describe(&f.app, &f.host, &d).await.unwrap();
        assert_eq!(said.fields.get(FACET_CONSOLE), Some(&json!("")));
    }

    /// A server that offers nothing but a look into the file still gets its games: file by file, and without a word on
    /// how the library is set up.
    #[tokio::test]
    async fn one_file_is_known_without_the_library_list() {
        #[derive(Clone)]
        struct Bare(Folder);
        impl HostApi for Bare {
            type Ctx = ();
            async fn read_scan_file(&self, c: (), h: HeaderMap, q: ReadScanFileParams) -> Result<Response, Problem> {
                self.0.read_scan_file(c, h, q).await
            }
        }
        let f = fixture(false).await;
        let (_socket, host) = serve(Bare(f.server.clone())).await;
        assert_eq!(host.list_libraries().await.unwrap_err().status, 501);
        let one = async |path: &str, b: &[u8]| {
            f.put(path, b);
            let size = Some(b.len() as i64);
            let ask = Identify { library: "1".into(), kind: LIBRARY_KIND.into(), path: path.into(), size, ..Default::default() };
            identify_file(f.app.clone(), &host, ask).await.unwrap()
        };
        let game = one("games/Made Up Quest (USA).sfc", &fixture::snes("MADE UP QUEST")).await;
        assert_eq!((game.claim, game.kind.as_deref(), game.module_kind.as_deref()), (true, Some(GAME_KIND), Some(GAME_KIND)));
        assert!(!one("games/notes.txt", b"nothing").await.claim);
        f.finish().await;
        assert_eq!(store::console_at(&f.app.db().unwrap(), 1, "games/Made Up Quest (USA).sfc"), "snes");
    }

    /// A folder of games is told apart by what is in the files: headers, checksums and serials are kept before any
    /// source is asked, a disc's tracks are its game's, and versions of one game share a tile.
    #[tokio::test]
    async fn games_are_known_by_their_contents() {
        let f = fixture(false).await;
        let rom = fixture::snes("MADE UP QUEST");
        f.put("Cartridges/Made Up Quest (USA).sfc", &rom);
        f.put("Cartridges/Made Up Quest (Europe).sfc", &fixture::snes("MADE UP QUEST E"));
        f.put("Cartridges/readme.txt", b"hello");
        let disc = fixture::raw(&fixture::ps1("SLUS_123.45"));
        f.put("Discs/Other.bin", &disc);
        f.put("Discs/Other.cue", b"FILE \"Other.bin\" BINARY\n  TRACK 01 MODE2/2352\n");
        let games = f.send("Cartridges").await;
        assert_eq!(games.len(), 2, "{games:?}");
        let usa = &games["Cartridges/Made Up Quest (USA).sfc"];
        assert_eq!(usa.kind.as_deref(), Some(GAME_KIND));
        let discs = f.send("Discs").await;
        assert_eq!(discs.len(), 1, "{discs:?}");
        assert_eq!(discs["Discs/Other.cue"].files, ["Discs/Other.bin"]);
        assert_eq!(f.app.scans.of("1").unwrap().consoles, [("ps1".to_string(), 1), ("snes".to_string(), 2)].into());

        let d = f.describe(7, "Cartridges/Made Up Quest (USA).sfc", usa).await;
        assert_eq!(d.fields[FACET_CONSOLE], json!("snes"));
        f.describe(8, "Discs/Other.cue", &discs["Discs/Other.cue"]).await;
        assert!(f.app.hooks.busy());
        f.finish().await;
        assert!(!f.app.hooks.busy());
        let row = f.app.game_row(7).unwrap().unwrap();
        assert_eq!((row.console.as_str(), row.crcs.first()), ("snes", Some(&crc32fast::hash(&rom))), "{row:?}");
        let row = f.app.game_row(8).unwrap().unwrap();
        assert!(row.console == "ps1" && row.serial.contains("123"), "{row:?}");

        let versions = store::versions_of(&f.app.db().unwrap(), 1, "Cartridges/Made Up Quest (USA).sfc").unwrap();
        assert!(versions.iter().any(|v| v.path.ends_with("(Europe).sfc")), "versions don't share a tile: {versions:?}");

        // Nothing has changed, so nothing is read again.
        let before = *lock(&f.server.reads);
        assert_eq!(f.send("Cartridges").await.len(), 2);
        assert_eq!(*lock(&f.server.reads), before, "unchanged files were read again");
    }

    /// What is beside a game goes with it: its pictures as the item's artwork, and its NFO, gamelist.xml entry and
    /// `.wittyplay` read for its details.
    #[tokio::test]
    async fn a_game_brings_what_is_beside_it() {
        let f = fixture(true).await;
        f.put("SNES/Made Up Quest (USA).sfc", &fixture::snes("MADE UP QUEST"));
        f.put("SNES/Made Up Quest (USA).nfo", b"<game><title>By the NFO</title><plot>A plot.</plot></game>");
        f.put("SNES/Made Up Quest (USA)-boxart.png", &png());
        f.put("SNES/Made Up Quest (USA)-fanart.png", &png());
        f.put("SNES/Listed (USA).sfc", &fixture::snes("LISTED"));
        f.put(
            "SNES/gamelist.xml",
            b"<gameList><game><path>./Listed (USA).sfc</path><name>By the list</name><genre>Puzzle</genre></game></gameList>",
        );
        let games = f.send("SNES").await;
        assert_eq!(games.len(), 2, "{games:?}");
        let g = &games["SNES/Made Up Quest (USA).sfc"];
        let art = g.artwork.as_ref().expect("artwork");
        assert_eq!(art.poster.as_deref(), Some("Made Up Quest (USA)-boxart.png"));
        assert_eq!(art.backdrop.as_deref(), Some("Made Up Quest (USA)-fanart.png"));
        assert!(g.files.contains(&"SNES/Made Up Quest (USA).nfo".to_string()), "{:?}", g.files);
        let d = f.describe(7, "SNES/Made Up Quest (USA).sfc", g).await;
        assert_eq!(d.title.as_deref(), Some("By the NFO"));
        assert_eq!(d.fields.get("wittyplay.overview"), Some(&json!("A plot.")));
        let d = f.describe(8, "SNES/Listed (USA).sfc", &games["SNES/Listed (USA).sfc"]).await;
        assert_eq!(d.title.as_deref(), Some("By the list"));
        assert_eq!(d.fields.get("wittyplay.genres"), Some(&json!(["Puzzle"])));
        f.finish().await;
    }

    /// PLAY-561: which version of a game leads its tile goes by the library's own order of regions, and by the server's
    /// for a library without one.
    #[tokio::test]
    async fn a_scan_puts_versions_in_the_librarys_order() {
        if !crate::testhost::alone() {
            return;
        }
        let f = fixture(false).await;
        for (region, inside) in [("USA", "QUEST U"), ("Japan", "QUEST J"), ("Europe", "QUEST E")] {
            f.put(&format!("A/Made Up Quest ({region}).sfc"), &fixture::snes(inside));
        }
        wittyplay_archive::set_region_order("europe");
        for (own, leads) in [(Some("japan"), "Japan"), (Some("usa"), "USA"), (None, "Europe")] {
            wittyplay_archive::set_library_orders(own.map(|o| (1, o.to_string())));
            let db = f.app.db().unwrap();
            store::regions_changed(&db, 1).unwrap();
            f.send("A").await;
            f.finish().await;
            for region in ["USA", "Japan", "Europe"] {
                let g = store::listed_game(&db, 1, &format!("A/Made Up Quest ({region}).sfc")).unwrap();
                assert_eq!(g.version_of.is_empty(), region == leads, "{own:?}: {region} {g:?}");
            }
        }
        wittyplay_archive::set_region_order("");
    }

    /// Firmware in a BIOS folder is no game, and is put where its core looks.
    #[tokio::test]
    async fn a_bios_folder_is_looked_through() {
        let f = fixture(false).await;
        f.put("BIOS/firmware.bin", b"made up firmware");
        assert!(f.send("BIOS").await.is_empty());
        assert_eq!(std::fs::read(f.app.system_dir().unwrap().join("firmware.bin")).unwrap(), b"made up firmware");
    }

    /// A scan stopped from WittyPlay forgets nothing it didn't get to.
    #[tokio::test]
    async fn a_stopped_scan_forgets_nothing() {
        let f = fixture(false).await;
        f.put("A/One (USA).sfc", &fixture::snes("ONE"));
        f.put("B/Two (USA).sfc", &fixture::snes("TWO"));
        f.send("A").await;
        f.send("B").await;
        f.finish().await;
        let db = f.app.db().unwrap();
        let known = |p: &str| store::listed_game(&db, 1, p).is_ok();
        f.send("A").await;
        f.app.hooks.stopping(1);
        f.finish().await;
        assert!(known("B/Two (USA).sfc"), "a stopped scan forgot a game");
        f.send("A").await;
        f.finish().await;
        assert!(known("A/One (USA).sfc") && !known("B/Two (USA).sfc"));
    }

    #[tokio::test]
    async fn a_scan_takes_the_librarys_chosen_console_for_a_shared_file_type() {
        let f = fixture(false).await;
        // Several consoles use `.bin`, and nothing here says which.
        f.put("Stuff/Made Up.bin", &[7; 4096]);
        f.send("Stuff").await;
        f.finish().await;
        let db = f.app.db().unwrap();
        assert!(store::listed_game(&db, 1, "Stuff/Made Up.bin").is_err());
        let admin = crate::web::Who { id: 1, admin: true, ..Default::default() };
        crate::api::library::console_choice::do_put(&f.app, &f.host, &admin, 1, br#"{"console":"a2600"}"#).await.unwrap();
        f.send("Stuff").await;
        f.finish().await;
        assert_eq!(store::listed_game(&db, 1, "Stuff/Made Up.bin").unwrap().console, "a2600");
    }
}
