//! One scan of one library, from its first batch of files to its last call.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use wittyplay_store::Db;

use crate::detect::{GameVerdict, REVIEW_BLOCKED, REVIEW_NEEDS, console_name, fresh_consoles};
use crate::gopath;
use crate::index::ArchiveIndex;
use crate::names::{clean_name, sort_title, title_case};
use crate::sets::{Candidate, GameFile, file_base_name, link_versions};
use crate::{Cancel, ScanError, ScanFile, ScanIdentified, ScanItem, ScanLibrary};
use wittyplay_gameid as gameid;

/// What a person with an encrypted game can do: nothing here decrypts one, or looks for keys, but
/// a copy they decrypted themselves plays like any other game.
pub const DECRYPTED_COPY_PLAYS: &str = "A copy you decrypted yourself, from a console you own, will play.";

fn problem_text_of(problem: &str, proof: &str) -> String {
    match problem {
        "encrypted" => format!(
            "This game file is encrypted, as it came from the console or the store. It can't be played here, and this server won't decrypt it. {DECRYPTED_COPY_PLAYS}"
        ),
        _ => proof.to_string(),
    }
}

/// Says why a game can't play as it is, from what the scan found (`encrypted`).
pub fn problem_text(problem: &str, proof: &str) -> String {
    problem_text_of(problem, proof)
}

/// Reads a title from a file's name. A disc's number isn't part of its title, and neither is the
/// way a web address writes it. What's inside says more than the archive's name does about its
/// region, as sets name archives after the game alone.
fn game_file_title(stem: &str, v: &GameVerdict) -> (String, String) {
    let (disc, _, mut rest) = gameid::disc_in(stem);
    if gameid::is_slug(stem) {
        rest = title_case(&gameid::unslug(&rest));
    }
    let (title, mut tags) = clean_name(&rest);
    if tags.is_empty() && !v.entry.is_empty() {
        let b = gopath::base(&v.entry);
        tags = clean_name(&b[..b.len() - gopath::ext(&b).len()]).1;
    }
    if tags.is_empty() {
        tags = v.region.clone();
    }
    if disc > 0 && tags.is_empty() {
        tags = format!("Disc {disc}");
    }
    (title, tags)
}

/// A game the scan answers, with which game it's another version of.
pub(crate) struct ListedGame {
    pub c: Candidate,
    pub version_of: String,
    pub version_label: String,
}

#[derive(Serialize, Deserialize)]
struct SavedDisc {
    disc: i32,
    path: String,
}

/// Told how far the scan has got: files done, files in all, and the name of the console it's
/// sorting games into now, or "".
pub type Report = Arc<dyn Fn(usize, usize, &str) + Send + Sync>;

#[derive(Default)]
struct Found {
    by_console: HashMap<String, usize>,
    sorting: String,
}

struct Shared {
    current: Mutex<String>,
    found: Mutex<Found>,
}

impl Shared {
    fn sorting_name(&self) -> String {
        let c = self.found.lock().unwrap_or_else(|e| e.into_inner()).sorting.clone();
        if c.is_empty() { c } else { console_name(&c) }
    }
}

struct Inner {
    ix: ArchiveIndex,
    last: Instant,
}

/// One scan of one library, from its first batch of files to its last call ([`Scan::finish`]).
pub struct Scan {
    /// Its id.
    pub id: String,
    /// The library.
    pub library: ScanLibrary,
    /// When it began.
    pub started: Instant,
    report: Option<Report>,
    db: Option<Arc<Db>>,
    inner: Mutex<Inner>,
    shared: Arc<Shared>,
    total: AtomicI64,
    received: AtomicI64,
}

impl Scan {
    /// Starts a scan of a library. `db` may be `None`: nothing is remembered past the scan.
    /// `report`, when set, is told how far the scan has got whenever that moves: the files of a
    /// batch judged, of the scan's total, and then `finish`'s work, also counted in files; with the
    /// name of the console it's sorting games into now, or "". It's called often, from the
    /// caller's thread, and has to be quick.
    pub fn begin(db: Option<Arc<Db>>, id: &str, library: ScanLibrary, report: Option<Report>) -> Scan {
        fresh_consoles();
        let shared = Arc::new(Shared { current: Mutex::new(String::new()), found: Mutex::new(Found::default()) });
        let mut ix = ArchiveIndex::new(db.clone(), library.id);
        let sh = shared.clone();
        ix.reading = Some(Arc::new(move |p: &str| *sh.current.lock().unwrap_or_else(|e| e.into_inner()) = gopath::file_base(p)));
        let sh = shared.clone();
        ix.on_game = Some(Arc::new(move |console: &str| {
            let mut f = sh.found.lock().unwrap_or_else(|e| e.into_inner());
            *f.by_console.entry(console.to_string()).or_default() += 1;
            f.sorting = console.to_string();
        }));
        Scan {
            id: id.into(),
            library,
            started: Instant::now(),
            report,
            db,
            inner: Mutex::new(Inner { ix, last: Instant::now() }),
            shared,
            total: AtomicI64::new(0),
            received: AtomicI64::new(0),
        }
    }

    /// The console the library is held to, or auto.
    fn library_console(&self) -> String {
        if self.library.facet.is_empty() { wittyplay_core::AUTO.to_string() } else { self.library.facet.clone() }
    }

    /// Takes in a batch of files, in the order the walk found them. `total` is how many the walk
    /// found in all, when it says (0 when it doesn't).
    pub fn add(&self, cancel: &Cancel, files: &[ScanFile], total: usize) -> Result<(), ScanError> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.last = Instant::now();
        if total > 0 {
            self.total.store(total as i64, Ordering::SeqCst);
        }
        let base = self.received.load(Ordering::SeqCst) as usize;
        let all = (self.total.load(Ordering::SeqCst) as usize).max(base + files.len());
        if let Some(r) = &self.report {
            let (r, sh) = (r.clone(), self.shared.clone());
            g.ix.on_file = Some(Arc::new(move |done| r(base + done, all, &sh.sorting_name())));
        }
        let col = self.library_console();
        let res = wittyplay_archive::in_library(self.library.id, || g.ix.add(cancel, &col, files));
        g.ix.on_file = None;
        self.received.fetch_add(files.len() as i64, Ordering::SeqCst);
        if let Some(r) = &self.report
            && res.is_ok()
        {
            r(base + files.len(), all, &self.shared.sorting_name());
        }
        res
    }

    /// How many games the files judged so far hold for each console, and in all: a count for the
    /// pages to show while the scan goes on, before the games are put together (a game on several
    /// discs counts once for each until then).
    pub fn found(&self) -> (HashMap<String, usize>, usize) {
        let f = self.shared.found.lock().unwrap_or_else(|e| e.into_inner());
        let all = f.by_console.values().sum();
        (f.by_console.clone(), all)
    }

    /// How far the scan has got: the files received, of how many, and the archive being read.
    pub fn progress(&self) -> (usize, usize, String) {
        let cur = self.shared.current.lock().unwrap_or_else(|e| e.into_inner()).clone();
        (self.received.load(Ordering::SeqCst) as usize, self.total.load(Ordering::SeqCst) as usize, cur)
    }

    /// When the server last sent this scan something.
    pub fn last_heard(&self) -> Instant {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).last
    }

    /// Lets go of what the scan holds open (its archive reader).
    pub fn close(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).ix.close();
    }

    /// Works out every game the library holds now, keeps what the scan learned, and answers the
    /// server. `offline` are folders that couldn't be read this time: what's known about their
    /// files stays.
    pub fn finish(&self, cancel: &Cancel, offline: &[String]) -> Result<ScanIdentified, ScanError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Which version leads a game goes by the library's own order of regions.
        let r = wittyplay_archive::in_library(self.library.id, || self.finish_inner(&mut guard.ix, cancel, offline));
        guard.ix.close();
        r
    }

    fn finish_inner(&self, ix: &mut ArchiveIndex, cancel: &Cancel, offline: &[String]) -> Result<ScanIdentified, ScanError> {
        let console = self.library_console();
        // Roots in the library's order, then any the files name that it doesn't.
        let mut roots: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for r in &self.library.paths {
            let r = gopath::clean(r);
            if seen.insert(r.clone()) {
                roots.push(r);
            }
        }
        for f in &ix.files {
            if seen.insert(f.root.clone()) {
                roots.push(f.root.clone());
            }
        }
        let report = self.report.clone();
        let mut prog = (0usize, ix.files.len());
        let step = |p: &mut (usize, usize)| {
            p.0 += 1;
            if let Some(r) = &report {
                r(p.0, p.1, "");
            }
        };
        let mut found: Vec<Vec<GameFile>> = Vec::with_capacity(roots.len());
        for root in &roots {
            if cancel.is_cancelled() {
                break;
            }
            let mut f = |_: ()| ();
            let _ = &mut f;
            let mut counter = prog;
            let mut cb = || {
                step(&mut counter);
            };
            let v = ix.game_files(root, &console, Some(&mut cb));
            prog = counter;
            found.push(v);
        }
        prog.0 = ix.files.len(); // files under no root count as looked at
        for f in &found {
            prog.1 += ix.checksums_wanted(f);
        }
        let mut games: Vec<ListedGame> = Vec::new();
        for f in found {
            if cancel.is_cancelled() {
                break;
            }
            let mut counter = prog;
            let mut cb = || step(&mut counter);
            let merged = ix.merge_games(f, Some(&mut cb));
            prog = counter;
            for c in merged {
                games.push(ListedGame { c, version_of: String::new(), version_label: String::new() });
            }
        }
        if cancel.is_cancelled() {
            ix.save_verdicts();
            return Err(ScanError::Cancelled);
        }
        let own: HashSet<String> = ix.decisions.iter().filter(|(_, d)| d.action == "own").map(|(p, _)| p.clone()).collect();
        let heads = self.previous_heads();
        link_versions(&mut games, &own, &heads);

        ix.save(offline.is_empty());
        ix.save_notes(!offline.is_empty())?;
        let items: Vec<ScanItem> = games.iter().map(scan_item).collect();
        self.save_listed(&games, &items, offline)?;
        let result = self.result(ix, &games);
        if let Some(r) = &self.report {
            r(prog.1, prog.1, "");
        }
        Ok(ScanIdentified { items, result })
    }

    /// The games other versions were under after the last scan.
    fn previous_heads(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        let Some(db) = &self.db else { return out };
        let c = db.lock();
        if let Ok(mut st) = c.prepare("SELECT DISTINCT version_of FROM game_items WHERE library = ? AND version_of <> ''")
            && let Ok(rows) = st.query_map(params![self.library.id], |r| r.get::<_, String>(0))
        {
            out.extend(rows.flatten());
        }
        out
    }

    /// Keeps what the scan answered: the games, their versions and discs, and the serial each file
    /// says it is. A game under a folder that couldn't be read stays as it was.
    fn save_listed(&self, games: &[ListedGame], items: &[ScanItem], offline: &[String]) -> Result<(), ScanError> {
        let Some(db) = &self.db else { return Ok(()) };
        let mut c = db.lock();
        let tx = c.transaction()?;
        let mut keep: HashSet<&str> = HashSet::new();
        let lib = self.library.id;
        for (i, g) in games.iter().enumerate() {
            keep.insert(&g.c.path);
            let mut discs = String::new();
            if g.c.discs.len() > 1 {
                let list: Vec<SavedDisc> = g.c.discs.iter().map(|d| SavedDisc { disc: d.disc, path: d.path.clone() }).collect();
                discs = serde_json::to_string(&list).unwrap_or_default();
            }
            tx.execute(
                "INSERT INTO game_items(library, path, version_of, label, tagline, discs) VALUES(?,?,?,?,?,?)
                 ON CONFLICT(library, path) DO UPDATE SET version_of = excluded.version_of, label = excluded.label, tagline = excluded.tagline, discs = excluded.discs",
                params![lib, g.c.path, g.version_of, g.version_label, items[i].tagline, discs],
            )?;
            if let Some(v) = &g.c.verdict
                && !v.serial.is_empty()
            {
                tx.execute("INSERT INTO game_serials(library, path, serial) VALUES(?,?,?) ON CONFLICT(library, path) DO UPDATE SET serial = excluded.serial", params![lib, g.c.path, v.serial])?;
            }
        }
        let gone: Vec<String> = {
            let mut st = tx.prepare("SELECT path FROM game_items WHERE library = ?")?;
            let rows = st.query_map(params![lib], |r| r.get::<_, String>(0))?;
            rows.flatten().filter(|p| !keep.contains(p.as_str()) && !under_any(p, offline)).collect()
        };
        for p in gone {
            tx.execute("DELETE FROM game_items WHERE library = ? AND path = ?", params![lib, p])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Says what came of the scan: what someone comes to the activity panel to find out is how many
    /// games there are, and whether any of them want their attention.
    fn result(&self, ix: &ArchiveIndex, games: &[ListedGame]) -> String {
        let n = games.iter().filter(|g| g.version_of.is_empty()).count();
        let plural = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{} {many}", format_count(n)) };
        let mut out = format!("Found {} in {}.", plural(n, "game", "games"), go_duration(self.started.elapsed()));
        let mut counts: HashMap<String, usize> = HashMap::new();
        if let Some(db) = &self.db {
            counts = crate::store::review_counts(db, self.library.id).unwrap_or_default();
        } else {
            for note in &ix.notes {
                *counts.entry(note.kind.clone()).or_default() += 1;
            }
        }
        let c = |k: &str| counts.get(k).copied().unwrap_or(0);
        if c(REVIEW_NEEDS) > 0 {
            out.push_str(&format!(" {} a look.", plural(c(REVIEW_NEEDS), "file needs", "files need")));
        }
        if c(REVIEW_BLOCKED) > 0 {
            out.push_str(&format!(" {} can't play.", plural(c(REVIEW_BLOCKED), "game", "games")));
        }
        out
    }
}

/// A game as the server lists it.
fn scan_item(g: &ListedGame) -> ScanItem {
    let c = &g.c;
    let v = c.verdict.clone().unwrap_or_default();
    let mut it = ScanItem {
        kind: "game".into(),
        size: c.size,
        mtime: c.mtime,
        version_of: gopath::native(&g.version_of),
        version_label: g.version_label.clone(),
        ..Default::default()
    };
    if c.discs.len() > 1 {
        it.files = c.discs.iter().map(|d| gopath::native(&d.path)).collect();
    } else {
        it.files = vec![gopath::native(&c.path)];
    }
    let (title, tagline) = game_file_title(&file_base_name(&c.path, &v), &v);
    it.sort_title = sort_title(&title);
    it.title = title;
    it.tagline = tagline;
    it.container = gopath::file_ext(&c.path).to_lowercase().trim_start_matches('.').to_string();
    if !c.console.is_empty() {
        it.facets = HashMap::from([("console".to_string(), c.console.clone())]);
    }
    it
}

fn under_any(p: &str, dirs: &[String]) -> bool {
    dirs.iter().any(|d| {
        let d = gopath::clean(d);
        gopath::rel(&d, p).is_some_and(|r| gopath::is_local(&r)) || d == p
    })
}

/// Writes a number with commas: 2,292.
pub(crate) fn format_count(n: usize) -> String {
    let mut s = n.to_string();
    let mut i = s.len() as i64 - 3;
    while i > 0 {
        s.insert(i as usize, ',');
        i -= 3;
    }
    s
}

/// How Go writes a duration of whole seconds: `5s`, `2m3s`, `1h0m0s`.
fn go_duration(d: std::time::Duration) -> String {
    let secs = (d.as_secs_f64() + 0.5) as u64;
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    if h > 0 {
        format!("{h}h{m}m{s}s")
    } else if m > 0 {
        format!("{m}m{s}s")
    } else {
        format!("{s}s")
    }
}
