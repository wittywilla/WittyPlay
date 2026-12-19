//! The scan's tests, ported from the Go package's. Everything in them is made up.

mod archives;
mod cancel;
mod detect;
mod games;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Once};

use wittyplay_gameid::fixture;
use wittyplay_store::Db;

use crate::detect::{GameVerdict, REVIEW_BLOCKED, REVIEW_NEEDS, fresh_consoles};
use crate::gopath;
use crate::index::{ArchiveIndex, GameFileNote};
use crate::sets::Candidate;
use crate::{Cancel, Scan, ScanError, ScanFile, ScanIdentified, ScanLibrary};

/// Tests that change the owner's order of regions run one at a time.
static REGIONS: Mutex<()> = Mutex::new(());

pub(crate) fn region_lock() -> MutexGuard<'static, ()> {
    REGIONS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Points the archive crate at its worker program, which is built beside the test program. False
/// (with a note) when it hasn't been.
pub(crate) fn archive_worker() -> bool {
    use std::sync::OnceLock;
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let name = format!("wittyplay-archive-worker{}", std::env::consts::EXE_SUFFIX);
        match exe.parent().and_then(|d| d.parent()).map(|d| d.join(&name)) {
            Some(p) if p.exists() => {
                wittyplay_archive::set_worker_program(p);
                true
            }
            _ => {
                eprintln!("skipped: build the archive worker first (cargo build -p wittyplay-archive --bins)");
                false
            }
        }
    })
}

/// A path as the crate hands paths out: native separators, even where a test joined with `/`.
pub(crate) fn s(p: &Path) -> String {
    crate::gopath::native(&p.to_string_lossy())
}

/// Lists a folder as the server's scan walk sends it: every regular file, in the order found,
/// leaving out names that start with "." or "$" and following no linked folder.
pub(crate) fn walk(root: &Path) -> Vec<ScanFile> {
    fn go(dir: &Path, root: &Path, out: &mut Vec<ScanFile>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.starts_with('$') {
                continue;
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                go(&e.path(), root, out);
            } else if t.is_file() {
                let Ok(m) = e.metadata() else { continue };
                let mtime =
                    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
                out.push(ScanFile { path: s(&e.path()), root: s(root), size: m.len() as i64, mtime });
            }
        }
    }
    let mut out = Vec::new();
    go(root, root, &mut out);
    out
}

/// Makes the database, in a folder of the test's own.
pub(crate) fn test_db() -> (tempfile::TempDir, Arc<Db>) {
    static ONCE: Once = Once::new();
    ONCE.call_once(crate::store::register);
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(dir.path()).unwrap());
    (dir, db)
}

impl ArchiveIndex {
    /// What a scan of one root finds: the files sent in one batch.
    pub(crate) fn discover(&mut self, root: &Path, console: &str) -> Result<Vec<Candidate>, ScanError> {
        self.discover_with(&Cancel::new(), root, console)
    }

    pub(crate) fn discover_with(&mut self, cancel: &Cancel, root: &Path, console: &str) -> Result<Vec<Candidate>, ScanError> {
        fresh_consoles();
        self.add(cancel, console, &walk(root))?;
        let found = self.game_files(&gopath::clean(&s(root)), console, None);
        Ok(self.merge_games(found, None))
    }
}

/// Lists the games under a root, remembering nothing.
pub(crate) fn discover_games(root: &Path, console: &str) -> Vec<Candidate> {
    let mut ix = ArchiveIndex::new(None, 0);
    let c = ix.discover(root, console).unwrap();
    ix.close();
    c
}

/// Counts, by extension, game-like files a library can't use. An archive that can't be read at all
/// counts by why instead.
pub(crate) fn skipped_game_files(root: &Path, console: &str) -> std::collections::BTreeMap<String, usize> {
    let mut ix = ArchiveIndex::new(None, 0);
    let _ = ix.discover(root, console);
    let mut out = std::collections::BTreeMap::new();
    for n in &ix.notes {
        if n.kind == REVIEW_NEEDS || n.kind == REVIEW_BLOCKED {
            let mut key = gopath::file_ext(&n.path).to_lowercase();
            if let Some(code) = problem_code(&n.reason) {
                key = code.to_string();
            }
            *out.entry(key).or_default() += 1;
        }
    }
    ix.close();
    out
}

/// Reads back which archive problem a note is about.
fn problem_code(reason: &str) -> Option<&'static str> {
    use wittyplay_archive::{ERR_DAMAGED, ERR_ENCRYPTED, ERR_TOO_BIG, ERR_TOO_MANY, ERR_UNSAFE};
    [ERR_ENCRYPTED.code, ERR_DAMAGED.code, ERR_TOO_BIG.code, ERR_TOO_MANY.code, ERR_UNSAFE.code]
        .into_iter()
        .find(|c| reason == crate::detect::archive_problem(c))
}

/// Runs a whole scan of a library through begin, add and finish, the files sent in batches as the
/// server sends them.
pub(crate) fn scan_library(db: &Arc<Db>, lib: &ScanLibrary) -> ScanIdentified {
    let c = Cancel::new();
    let sc = Scan::begin(Some(db.clone()), "test", lib.clone(), None);
    let mut files = Vec::new();
    for root in &lib.paths {
        files.extend(walk(Path::new(root)));
    }
    for batch in files.chunks(3) {
        // small batches: a sheet can come after what it names
        sc.add(&c, batch, 0).unwrap();
    }
    let out = sc.finish(&c, &[]).unwrap();
    sc.close();
    out
}

/// What a scan's candidates are, as "relative path=console", sorted.
pub(crate) fn names(c: &[Candidate], root: &Path) -> Vec<String> {
    let mut out: Vec<String> = c.iter().map(|x| format!("{}={}", gopath::rel(&s(root), &x.path).unwrap_or_default(), x.console)).collect();
    out.sort();
    out
}

pub(crate) fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

pub(crate) fn put(root: &Path, rel: &str, b: &[u8]) -> PathBuf {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}

pub(crate) fn put_zip(root: &Path, rel: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
    use std::io::Write;
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let f = std::fs::File::create(&p).unwrap();
    let mut w = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, b) in files {
        w.start_file(*name, opts).unwrap();
        w.write_all(b).unwrap();
    }
    w.finish().unwrap();
    p
}

pub(crate) fn write_files(root: &Path, files: &[&str]) {
    for f in files {
        put(root, f, &game_bytes(f));
    }
}

/// Makes a file with what a real game of that kind has, so that a scan believes it. Anything else
/// gets one byte.
pub(crate) fn game_bytes(name: &str) -> Vec<u8> {
    let mut b = header_bytes(name);
    // Different games have different contents, and checksums would say so.
    if b.len() > 1024 {
        let n = b.len();
        let t = &mut b[n - 256..];
        let m = name.len().min(256);
        t[..m].copy_from_slice(&name.as_bytes()[..m]);
    }
    b
}

fn header_bytes(name: &str) -> Vec<u8> {
    match gopath::ext(name).to_lowercase().as_str() {
        ".sfc" | ".smc" => fixture::snes("MADE UP GAME"),
        ".nes" => fixture::nes(),
        ".gba" => fixture::gba("MADE UP", "AXXE"),
        ".gb" | ".gbc" => fixture::gb("MADE UP"),
        ".n64" | ".z64" => fixture::n64("MADE UP", "NXXE"),
        ".nds" => fixture::nds("MADE UP", "AXXE"),
        ".md" | ".gen" => fixture::mega_drive("MADE UP", "GM 00000000-00"),
        ".sms" => fixture::master_system(false),
        ".gg" => fixture::master_system(true),
        ".pce" | ".a26" | ".ws" | ".vb" => vec![0; 64 << 10],
        _ => b"x".to_vec(),
    }
}

pub(crate) fn notes_by_rel(ix: &ArchiveIndex, root: &Path) -> std::collections::HashMap<String, GameFileNote> {
    ix.notes.iter().map(|n| (gopath::rel(&s(root), &n.path).unwrap_or_default(), n.clone())).collect()
}

/// What a scan of a root finds, and what it said about the rest.
pub(crate) fn discovered(root: &Path, console: &str) -> (Vec<String>, std::collections::HashMap<String, GameFileNote>) {
    let mut ix = ArchiveIndex::new(None, 0);
    let c = ix.discover(root, console).unwrap();
    let notes = notes_by_rel(&ix, root);
    ix.close();
    (names(&c, root), notes)
}

pub(crate) fn verdict_ok(v: &GameVerdict, console: &str) -> bool {
    v.console == console && v.left.is_empty()
}

mod real;
