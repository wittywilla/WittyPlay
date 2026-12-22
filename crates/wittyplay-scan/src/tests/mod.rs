//! The scan's tests. Everything in them is made up.

mod archives;
mod detect;
mod folder;
mod games;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Once};

use wittyplay_gameid::fixture;
use wittyplay_store::Db;

use crate::detect::{GameVerdict, Judge, REVIEW_BLOCKED, REVIEW_NEEDS};
use crate::folder::{Batch, Note};
use crate::gopath;
use crate::{Claim, PIECE, Scan, ScanFile, ScanLibrary, Source};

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

/// A folder on this machine as a source.
pub(crate) struct OnDisk {
    pub root: PathBuf,
    /// The time there is to answer in.
    pub left: std::time::Duration,
}

impl OnDisk {
    pub fn new(root: &Path) -> OnDisk {
        OnDisk { root: root.into(), left: std::time::Duration::from_secs(60) }
    }
}

impl Source for OnDisk {
    fn read_at(&self, path: &str, buf: &mut [u8], off: u64) -> std::io::Result<usize> {
        assert!(buf.len() <= PIECE, "a read of {} bytes at once", buf.len());
        wittyplay_gameid::ReadAt::read_at(&std::fs::File::open(self.root.join(path))?, buf, off)
    }
    fn size(&self, path: &str) -> Option<i64> {
        std::fs::metadata(self.root.join(path)).ok().filter(|m| m.is_file()).map(|m| m.len() as i64)
    }
    fn time_left(&self) -> std::time::Duration {
        self.left
    }
}

/// Lists a library as the server sends it: each folder's files, in the order of the walk, leaving
/// out names that start with "." or "$" and following no link.
pub(crate) fn walk(root: &Path) -> Vec<(String, Vec<ScanFile>)> {
    fn go(dir: &Path, rel: &str, out: &mut Vec<(String, Vec<ScanFile>)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        let (mut files, mut dirs) = (Vec::new(), Vec::new());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.starts_with('$') {
                continue;
            }
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                dirs.push((e.path(), path));
            } else if t.is_file() {
                let Ok(m) = e.metadata() else { continue };
                let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
                let crc = crc32fast::hash(&std::fs::read(e.path()).unwrap());
                files.push(ScanFile { path, size: m.len() as i64, mtime, crc });
            }
        }
        if !files.is_empty() {
            out.push((rel.into(), files));
        }
        for (d, rel) in dirs {
            go(&d, &rel, out);
        }
    }
    let mut out = Vec::new();
    go(root, "", &mut out);
    out
}

/// A game a scan of a whole folder found.
#[derive(Debug, Clone)]
pub(crate) struct Got {
    pub path: String,
    pub claim: Claim,
}

/// Runs every folder under a root through a scan.
pub(crate) fn feed(scan: &mut Scan, root: &Path) -> Vec<Got> {
    let mut out = Vec::new();
    for (folder, files) in walk(root) {
        let claims = scan.folder(&OnDisk::new(root), &folder, &files).unwrap();
        assert_eq!(claims.len(), files.len());
        out.extend(files.into_iter().zip(claims).filter_map(|(f, c)| Some(Got { path: f.path, claim: c? })));
    }
    out
}

fn library(id: i64, console: &str) -> ScanLibrary {
    ScanLibrary { id, console: console.into(), home: String::new() }
}

/// Makes the database, in a folder of the test's own.
pub(crate) fn test_db() -> (tempfile::TempDir, Arc<Db>) {
    static ONCE: Once = Once::new();
    ONCE.call_once(crate::store::register);
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(dir.path()).unwrap());
    (dir, db)
}

/// Lists the games under a root, remembering nothing.
pub(crate) fn discover_games(root: &Path, console: &str) -> Vec<Got> {
    feed(&mut Scan::new(None, library(0, console)), root)
}

/// Counts, by extension, game-like files a library can't use. An archive that can't be read at all
/// counts by why instead.
pub(crate) fn skipped_game_files(root: &Path, console: &str) -> std::collections::BTreeMap<String, usize> {
    let mut scan = Scan::new(None, library(0, console));
    feed(&mut scan, root);
    let mut out = std::collections::BTreeMap::new();
    for n in &scan.notes {
        if n.kind == REVIEW_NEEDS || n.kind == REVIEW_BLOCKED {
            let mut key = gopath::file_ext(&n.path).to_lowercase();
            if let Some(code) = problem_code(&n.reason) {
                key = code.to_string();
            }
            *out.entry(key).or_default() += 1;
        }
    }
    out
}

/// Reads back which archive problem a note is about.
fn problem_code(reason: &str) -> Option<&'static str> {
    use wittyplay_archive::{ERR_DAMAGED, ERR_ENCRYPTED, ERR_TOO_BIG, ERR_TOO_MANY, ERR_UNSAFE};
    [ERR_ENCRYPTED.code, ERR_DAMAGED.code, ERR_TOO_BIG.code, ERR_TOO_MANY.code, ERR_UNSAFE.code]
        .into_iter()
        .find(|c| reason == crate::detect::archive_problem(c))
}

/// Runs a whole scan of a library. Its games, and how many tiles they make.
pub(crate) fn scan_library(db: &Arc<Db>, id: i64, console: &str, root: &Path) -> (Vec<Got>, usize) {
    let mut scan = Scan::new(Some(db.clone()), library(id, console));
    let got = feed(&mut scan, root);
    (got, scan.finish(true).unwrap())
}

/// What a scan's games are, as "path=console", sorted.
pub(crate) fn names(c: &[Got]) -> Vec<String> {
    let mut out: Vec<String> = c.iter().map(|x| format!("{}={}", x.path, x.claim.console)).collect();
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

/// What a scan of a root finds, and what it said about the rest.
pub(crate) fn discovered(root: &Path, console: &str) -> (Vec<String>, std::collections::HashMap<String, Note>) {
    let mut scan = Scan::new(None, library(0, console));
    let got = feed(&mut scan, root);
    (names(&got), scan.notes.iter().map(|n| (n.path.clone(), n.clone())).collect())
}

/// What one file under a root is taken for.
pub(crate) fn judge_file(root: &Path, rel: &str, console: &str) -> GameVerdict {
    let source = OnDisk::new(root);
    let dir = gopath::dir(rel);
    let files: Vec<ScanFile> = walk(root).into_iter().filter(|(d, _)| gopath::clean(d) == dir).flat_map(|(_, f)| f).collect();
    let batch = Batch::new(&source, &dir, &files, false);
    let size = batch.file(rel).map_or(0, |f| f.size);
    Judge::new(&batch, &mut None).judge(rel, rel, console, size)
}

pub(crate) fn verdict_ok(v: &GameVerdict, console: &str) -> bool {
    v.console == console && v.left.is_empty()
}

mod real;
