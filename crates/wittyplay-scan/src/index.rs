//! One scan of one library: what's known about its files, remembered so that a scan reads a file
//! once and never again until it changes.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use rusqlite::params;
use wittyplay_archive::{Entry, Lister, Listing, SCAN_BUDGET};
use wittyplay_gameid::{self as gameid, Finding};
use wittyplay_store::Db;

use crate::detect::{GAME_JUDGE_VERSION, GameVerdict, HOW_CHOSEN, REVIEW_BLOCKED, REVIEW_IGNORED, accept, consoles};
use crate::gopath;
use crate::sets::{Candidate, GameFile, file_base_name, game_key, main_file_of, size_of};
use crate::{Cancel, ScanError, ScanFile};

/// What a scan keeps of one file it was sent, and what was made of it.
pub(crate) struct Scanned {
    pub path: String,
    pub root: String,
    pub rel: String,
    pub size: i64,
    pub mtime: i64,
    pub v: GameVerdict,
    /// `v` is this scan's verdict on it.
    pub judged: bool,
    /// A person said it isn't a game.
    pub ignored: bool,
}

#[derive(Clone)]
pub(crate) struct CachedVerdict {
    pub size: i64,
    pub mtime: i64,
    pub v: GameVerdict,
}

/// What a person said about a file.
#[derive(Debug, Clone, Default)]
pub(crate) struct GameDecision {
    /// `add`, `ignore`, or `own` (never treat as a version of another).
    pub action: String,
    pub console: String,
}

/// One file a scan didn't list as a game, or listed with something to say.
#[derive(Debug, Clone)]
pub(crate) struct GameFileNote {
    pub path: String,
    pub size: i64,
    pub kind: String,
    pub reason: String,
    pub suggest: Vec<String>,
    pub console: String,
}

type Told = Arc<dyn Fn(&str) + Send + Sync>;
type Counted = Arc<dyn Fn(usize) + Send + Sync>;

/// Folders that belong to an emulator rather than games.
fn game_skip_dir(n: &str) -> bool {
    matches!(
        n,
        "bios"
            | "system"
            | "saves"
            | "savestates"
            | "states"
            | "screenshots"
            | "boxart"
            | "covers"
            | "cover"
            | "images"
            | "media"
            | "manuals"
            | "__macosx"
            | "@eadir"
    )
}

/// The file that stands for a whole game kept as a folder, when `dir` is one: a PS3 disc's
/// PS3_DISC.SFB beside its PS3_GAME folder, or a Wii U game's code/*.rpx beside its meta folder.
/// Names are matched in any case.
pub(crate) fn dump_game(dir: &str) -> String {
    let Ok(rd) = std::fs::read_dir(dir) else { return String::new() };
    let entries: Vec<_> = rd.flatten().take(65).collect();
    if entries.len() > 64 {
        return String::new(); // a dump's root holds a handful of things; a folder of games holds more
    }
    let (mut sfb, mut ps3_game, mut code, mut meta) = (String::new(), String::new(), String::new(), String::new());
    for e in &entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        match name.to_lowercase().as_str() {
            "ps3_disc.sfb" if !is_dir => sfb = name,
            "ps3_game" if is_dir => ps3_game = name,
            "code" if is_dir => code = name,
            "meta" if is_dir => meta = name,
            _ => {}
        }
    }
    if !sfb.is_empty() && !ps3_game.is_empty() {
        return gopath::join(dir, &sfb);
    }
    if !code.is_empty() && !meta.is_empty() {
        let Ok(list) = std::fs::read_dir(gopath::join(dir, &code)) else { return String::new() };
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if !is_dir && gopath::ext(&name).eq_ignore_ascii_case(".rpx") {
                return gopath::join(&gopath::join(dir, &code), &name);
            }
        }
    }
    String::new()
}

/// Says where a link leads is inside `root`.
fn resolves_inside(p: &str, root: &str) -> bool {
    let (Ok(real), Ok(r)) = (std::fs::canonicalize(p), std::fs::canonicalize(root)) else { return false };
    let (real_s, r_s) = (real.to_string_lossy().replace('\\', "/"), r.to_string_lossy().replace('\\', "/"));
    let Some(rel) = gopath::rel(&r_s, &real_s) else { return false };
    gopath::is_local(&rel) && std::fs::metadata(&real).map(|m| m.is_file()).unwrap_or(false)
}

fn hidden_key(p: &str) -> String {
    gopath::clean(p).to_lowercase()
}

pub(crate) struct ArchiveIndex {
    pub db: Option<Arc<Db>>,
    pub library_id: i64,
    lister: Option<Lister>,
    /// Told about each archive that really has to be opened: on a slow network folder the first
    /// scan can take a while, and this shows it's moving.
    pub reading: Option<Told>,
    verdicts_loaded: bool,
    verdicts: HashMap<String, CachedVerdict>,
    pub seen_verdicts: HashMap<String, CachedVerdict>,
    pub fresh_verdicts: HashSet<String>,
    pub decisions: HashMap<String, GameDecision>,
    pub notes: Vec<GameFileNote>,
    pub last_library: String,
    peeked_at: HashSet<String>,
    told: HashSet<String>,
    /// What the server has sent so far, in the order its walk found it.
    pub files: Vec<Scanned>,
    sent: HashSet<String>,
    /// By root: what a sheet names, in lower case.
    pub hidden: HashMap<String, HashSet<String>>,
    /// A folder's dump file, once asked.
    dumps: HashMap<String, String>,
    /// Told how many files of the batch `add` is taking in are done.
    pub on_file: Option<Counted>,
    /// Told the console of each file `add` judges to be a game.
    pub on_game: Option<Told>,
}

impl ArchiveIndex {
    pub fn new(db: Option<Arc<Db>>, library_id: i64) -> ArchiveIndex {
        ArchiveIndex {
            db,
            library_id,
            lister: None,
            reading: None,
            verdicts_loaded: false,
            verdicts: HashMap::new(),
            seen_verdicts: HashMap::new(),
            fresh_verdicts: HashSet::new(),
            decisions: HashMap::new(),
            notes: Vec::new(),
            last_library: String::new(),
            peeked_at: HashSet::new(),
            told: HashSet::new(),
            files: Vec::new(),
            sent: HashSet::new(),
            hidden: HashMap::new(),
            dumps: HashMap::new(),
            on_file: None,
            on_game: None,
        }
    }

    pub fn close(&mut self) {
        if let Some(mut l) = self.lister.take() {
            l.close();
        }
    }

    fn open(&mut self, path: &str) -> &mut Lister {
        if self.reading.is_some() && !self.told.contains(path) {
            self.told.insert(path.to_string());
            if let Some(r) = &self.reading {
                r(path);
            }
        }
        self.lister.get_or_insert_with(Lister::new)
    }

    /// Says something had to be opened in an archive.
    #[cfg(test)]
    pub fn has_read(&self) -> bool {
        self.lister.is_some()
    }

    /// Reads what an archive holds, or says why it can't be read (the error's code).
    pub fn listing(&mut self, path: &str) -> Result<Listing, String> {
        match self.open(path).list(Path::new(path), SCAN_BUDGET) {
            Ok(l) => Ok(l),
            Err(e) => {
                let code = e.code();
                Err(if code.is_empty() { wittyplay_archive::ERR_DAMAGED.code.to_string() } else { code.to_string() })
            }
        }
    }

    /// Looks at the start of one file in an archive. A file that can't be reached says nothing, and
    /// doesn't count against the archive: see [`ArchiveIndex::peeked`].
    pub fn peek(&mut self, path: &str, e: &Entry) -> Finding {
        let Ok(b) = self.open(path).peek(Path::new(path), &e.name) else { return Finding::default() };
        self.peeked_at.insert(path.to_string());
        let size = if e.size <= 0 { b.len() as i64 } else { e.size };
        gameid::sniff_head(&b, size)
    }

    /// Says a look inside this archive really did read something.
    pub fn peeked(&self, path: &str) -> bool {
        self.peeked_at.contains(path)
    }

    // ---------------------------------------------------------------- taking files in

    /// Says a file the server sent is one to look at, and where it sits under its root. The server
    /// sends every file but what's under a name starting "." or "$"; folders that belong to an
    /// emulator, and everything inside a game kept as a folder but the one file that stands for it,
    /// are left out here, as the server's own walk used to.
    fn wanted(&mut self, f: &ScanFile) -> Option<String> {
        let root = gopath::clean(&f.root);
        let p = gopath::clean(&f.path);
        let rel = gopath::rel(&root, &p)?;
        if !gopath::is_local(&rel) {
            return None;
        }
        if gopath::base(&p).starts_with('.') {
            return None;
        }
        // Each folder on the way down, as the walk met it: one that's skipped, or a dump whose one
        // file this is (or isn't).
        let mut dir = root.clone();
        let parent = gopath::dir(&rel);
        let parts: Vec<&str> = if parent == "." { Vec::new() } else { parent.split('/').collect() };
        for i in -1..parts.len() as i64 {
            if i >= 0 {
                let name = parts[i as usize];
                if name.starts_with('.') || name.starts_with('$') || game_skip_dir(&name.to_lowercase()) {
                    return None;
                }
                dir = gopath::join(&dir, name);
            }
            let game = match self.dumps.get(&dir) {
                Some(g) => g.clone(),
                None => {
                    let g = dump_game(&dir);
                    self.dumps.insert(dir.clone(), g.clone());
                    g
                }
            };
            if !game.is_empty() {
                return if game == p { Some(rel) } else { None };
            }
        }
        // A link to a file is only followed when it stays inside the library's folder.
        let st = std::fs::symlink_metadata(&p).ok()?;
        if st.file_type().is_symlink() {
            if !resolves_inside(&p, &root) {
                return None;
            }
        } else if !st.is_file() {
            return None;
        }
        Some(rel)
    }

    /// Takes in a batch of the files the server's walk found, judging each as it comes. It stops
    /// between files, never within one, when `cancel` is set: a file not looked at must not be
    /// judged, as these verdicts are saved and believed by every scan after this one.
    pub fn add(&mut self, cancel: &Cancel, console: &str, files: &[ScanFile]) -> Result<(), ScanError> {
        self.load_verdicts();
        self.last_library = console.to_string();
        for (i, f) in files.iter().enumerate() {
            if cancel.is_cancelled() {
                self.save_verdicts();
                return Err(ScanError::Cancelled);
            }
            if i > 0
                && let Some(c) = &self.on_file
            {
                c(i); // the files before this one are judged
            }
            if self.sent.contains(&f.path) {
                continue;
            }
            let Some(rel) = self.wanted(f) else { continue };
            self.sent.insert(f.path.clone());
            let mut s = Scanned {
                path: gopath::inner(&f.path),
                root: gopath::clean(&f.root),
                rel,
                size: f.size,
                mtime: f.mtime,
                v: GameVerdict::default(),
                judged: false,
                ignored: false,
            };
            // What a sheet names is part of what it describes, whatever else it might be.
            if matches!(gopath::file_ext(&f.path).to_lowercase().as_str(), ".cue" | ".m3u" | ".gdi" | ".ccd" | ".toc")
                && let Ok(sheet) = gameid::read_sheet(Path::new(&f.path))
            {
                let h = self.hidden.entry(s.root.clone()).or_default();
                for named in &sheet.files {
                    h.insert(hidden_key(&named.to_string_lossy()));
                }
            }
            let is_hidden = self.hidden.get(&s.root).is_some_and(|h| h.contains(&hidden_key(&s.path)));
            if is_hidden {
                self.files.push(s);
                continue; // part of a sheet already seen
            }
            self.judge_scanned(&mut s, console);
            let game = s.judged && s.v.is_game();
            let c = s.v.console.clone();
            self.files.push(s);
            if game && let Some(g) = &self.on_game {
                g(&c);
            }
        }
        Ok(())
    }

    /// Decides about one file the server sent: what a person said, or its verdict.
    fn judge_scanned(&mut self, s: &mut Scanned, console: &str) {
        let d = self.decisions.get(&s.path).cloned();
        if let Some(d) = &d
            && d.action == "ignore"
        {
            s.ignored = true;
            return;
        }
        match d {
            Some(d) if d.action == "add" && consoles().by_id(&d.console).is_some() => {
                s.v = accept(&d.console, HOW_CHOSEN, 100, "You said what this is.")
            }
            _ => s.v = self.verdict_for(&s.path, &s.rel, console, s.size, s.mtime),
        }
        s.judged = true;
    }

    /// The first half of games: the files under one root that are games, each on its own. `step`,
    /// when set, is told about each file of the root looked at.
    pub fn game_files(&mut self, root: &str, console: &str, mut step: Option<&mut dyn FnMut()>) -> Vec<GameFile> {
        let mut found = Vec::new();
        for i in 0..self.files.len() {
            if self.files[i].root != root {
                continue;
            }
            if let Some(s) = step.as_mut() {
                s();
            }
            let (path, size, mtime, ignored, judged, v) = {
                let f = &self.files[i];
                (f.path.clone(), f.size, f.mtime, f.ignored, f.judged, f.v.clone())
            };
            if self.hidden.get(root).is_some_and(|h| h.contains(&hidden_key(&path))) {
                // A sheet that came later names it: it was never a file of its own.
                let key = format!("{console}|{path}");
                self.seen_verdicts.remove(&key);
                self.fresh_verdicts.remove(&key);
                continue;
            }
            if ignored {
                self.note_file(&path, size, REVIEW_IGNORED, "You said this isn't a game.", "", &[]);
                continue;
            }
            if !judged {
                continue;
            }
            let mut v = v;
            if !v.is_game() {
                if !v.left.is_empty() {
                    self.note_file(&path, size, &v.left, &v.why, "", &v.suggest);
                }
                continue;
            }
            if v.payload == 0 {
                v.payload = size_of(&main_file_of(&path));
            }
            let cand =
                Candidate { path: path.clone(), size, mtime, console: v.console.clone(), verdict: Some(v.clone()), discs: Vec::new() };
            let dir = gopath::file_dir(&path);
            let (key, disc, total) = game_key(&file_base_name(&path, &v));
            let mut g = GameFile { cand, verdict: v.clone(), dir, key, disc, total };
            if g.disc == 0 {
                // Discs are often kept in folders of their own: Game/Disc 2/game.cue.
                let parent = gopath::base(&g.dir);
                if parent != "." {
                    let (disc, total, rest) = gameid::disc_in(&parent);
                    if disc > 0 {
                        g.disc = disc;
                        g.total = total;
                        g.key = game_key(&rest).0;
                        g.dir = gopath::dir(&g.dir);
                    }
                }
            }
            if !v.problem.is_empty() {
                self.note_file(
                    &path,
                    size,
                    REVIEW_BLOCKED,
                    &format!("{} {}", crate::scan::problem_text(&v.problem, &v.proof), v.proof),
                    &v.console,
                    &[],
                );
            }
            found.push(g);
        }
        found
    }

    // ---------------------------------------------------------------- remembering

    /// Reads what the last scan decided about each file, and what people said.
    fn load_verdicts(&mut self) {
        if self.verdicts_loaded {
            return;
        }
        self.verdicts_loaded = true;
        let Some(db) = self.db.clone() else { return };
        let c = db.lock();
        if let Ok(mut st) = c.prepare("SELECT path, console, size, mtime, version, verdict FROM game_files WHERE library = ?")
            && let Ok(rows) = st.query_map(params![self.library_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
        {
            for (p, console, size, mtime, ver, raw) in rows.flatten() {
                if ver == GAME_JUDGE_VERSION
                    && let Ok(v) = serde_json::from_str::<GameVerdict>(&raw)
                {
                    self.verdicts.insert(format!("{console}|{p}"), CachedVerdict { size, mtime, v });
                }
            }
        }
        if let Ok(mut st) = c.prepare("SELECT path, action, console FROM game_decisions WHERE library = ?")
            && let Ok(rows) =
                st.query_map(params![self.library_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        {
            for (p, action, console) in rows.flatten() {
                self.decisions.insert(p, GameDecision { action, console });
            }
        }
    }

    /// Gives the verdict on a file, working it out only if it's new or changed.
    fn verdict_for(&mut self, p: &str, rel: &str, library: &str, size: i64, mtime: i64) -> GameVerdict {
        self.load_verdicts();
        let key = format!("{library}|{p}");
        if let Some(c) = self.verdicts.get(&key)
            && c.size == size
            && c.mtime == mtime
        {
            let c = c.clone();
            let v = c.v.clone();
            self.seen_verdicts.insert(key, c);
            return v;
        }
        let v = self.judge(p, rel, library, size);
        self.seen_verdicts.insert(key.clone(), CachedVerdict { size, mtime, v: v.clone() });
        self.fresh_verdicts.insert(key);
        if self.fresh_verdicts.len() >= 200 {
            self.save_verdicts();
        }
        v
    }

    /// Keeps what's been worked out, as it goes, so that a scan that's stopped on a huge library
    /// carries on from where it got to.
    pub fn save_verdicts(&mut self) {
        let Some(db) = self.db.clone() else { return };
        if self.fresh_verdicts.is_empty() {
            return;
        }
        let mut c = db.lock();
        let Ok(tx) = c.transaction() else { return };
        for key in &self.fresh_verdicts {
            let Some(cv) = self.seen_verdicts.get(key) else { continue };
            let Ok(b) = serde_json::to_string(&cv.v) else { continue };
            let (console, p) = key.split_once('|').unwrap_or((key, ""));
            if tx
                .execute(
                    "INSERT INTO game_files(library, path, console, size, mtime, version, verdict) VALUES(?,?,?,?,?,?,?)
                     ON CONFLICT(library, path) DO UPDATE SET console = excluded.console, size = excluded.size, mtime = excluded.mtime, version = excluded.version, verdict = excluded.verdict",
                    params![self.library_id, p, console, cv.size, cv.mtime, GAME_JUDGE_VERSION, b],
                )
                .is_err()
            {
                return;
            }
        }
        if tx.commit().is_ok() {
            self.fresh_verdicts.clear();
        }
    }

    /// Drops what's kept about files that have gone: every folder could be reached, so what wasn't
    /// seen is really gone.
    fn forget_verdicts(&self) {
        let Some(db) = &self.db else { return };
        let c = db.lock();
        for key in self.verdicts.keys() {
            if !self.seen_verdicts.contains_key(key) {
                let (console, p) = key.split_once('|').unwrap_or((key, ""));
                let _ = c
                    .execute("DELETE FROM game_files WHERE library = ? AND path = ? AND console = ?", params![self.library_id, p, console]);
            }
        }
    }

    /// Keeps what this scan worked out. `prune`: every folder was reachable, so a file that wasn't
    /// seen is gone.
    pub fn save(&mut self, prune: bool) {
        self.load_verdicts();
        self.save_verdicts();
        if prune {
            self.forget_verdicts();
        }
    }

    // ---------------------------------------------------------------- the review list

    /// Adds to what this scan has to say.
    pub fn note_file(&mut self, p: &str, size: i64, kind: &str, reason: &str, console: &str, suggest: &[String]) {
        self.notes.push(GameFileNote {
            path: p.into(),
            size,
            kind: kind.into(),
            reason: reason.into(),
            suggest: suggest.to_vec(),
            console: console.into(),
        });
    }

    /// Replaces what the last scan of these folders had to say. `keep_unreachable`: some folders
    /// couldn't be read, so what was said about their files stays.
    pub fn save_notes(&self, keep_unreachable: bool) -> Result<(), ScanError> {
        let Some(db) = &self.db else { return Ok(()) };
        let mut c = db.lock();
        let tx = c.transaction()?;
        if !keep_unreachable {
            tx.execute("DELETE FROM game_review WHERE library = ?", params![self.library_id])?;
        }
        for n in &self.notes {
            let b = if n.suggest.is_empty() { "[]".to_string() } else { serde_json::to_string(&n.suggest).unwrap_or_else(|_| "[]".into()) };
            tx.execute(
                "INSERT INTO game_review(library, path, size, kind, reason, suggest, console) VALUES(?,?,?,?,?,?,?)
                 ON CONFLICT(library, path) DO UPDATE SET size = excluded.size, kind = excluded.kind, reason = excluded.reason, suggest = excluded.suggest, console = excluded.console",
                params![self.library_id, n.path, n.size, n.kind, n.reason, b, n.console],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
