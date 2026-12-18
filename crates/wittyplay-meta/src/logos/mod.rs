//! WittyPlay's logo service (moved from the server's logo service, its game parts): consoles'
//! logos, for WittyPlay's cartridges, cases and console marks, and game studios'. Logos are never
//! bundled. A logo is downloaded only after an administrator agreed (WittyPlay Settings, Game
//! pictures), from Wikimedia Commons, whose files say what may be done with them. Either way it is
//! decoded and written again as a plain PNG, kept in WittyPlay's own folder, and served only by
//! WittyPlay, so a browser or an app never talks to the source. Console photos for the Consoles
//! tab come from the same place ([`console_photos`]).

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::imageops::FilterType as Resize;
use image::{ExtendedColorType, GrayImage, ImageEncoder, ImageReader, Limits, Luma, Rgba, RgbaImage};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use wittyplay_store::Db;

use crate::ctx::Ctx;
use crate::lazy::lazy_re;

pub mod console_photos;
pub mod cutout;
pub mod wikimedia;

pub use console_photos::{CONSOLE_WIKIDATA, PhotoVariant, console_photo_variants, console_wikidata_id, photo_variant_of};
pub use cutout::cut_out;
pub use wikimedia::{LogoClaim, WikimediaLogos, best_logo_file, free_logo_license, is_logo_preview};

/// The console kind of thing that can have a logo.
pub const LOGO_CONSOLE: &str = "console";
/// The game studio kind of thing that can have a logo.
pub const LOGO_GAME_STUDIO: &str = "gamestudio";

/// Not looked for yet.
pub const LOGO_PENDING: &str = "pending";
/// There is a file.
pub const LOGO_FOUND: &str = "found";
/// Looked, and no source has one.
pub const LOGO_NONE: &str = "none";
/// Someone chose the name alone.
pub const LOGO_TEXT: &str = "text";

/// The biggest picture taken, in bytes.
pub const MAX_LOGO_BYTES: usize = 8 << 20;
/// The most pixels a picture may have.
pub const MAX_LOGO_PIXELS: u64 = 25_000_000;
/// The widest a kept logo is.
pub const LOGO_WIDTH: u32 = 640;

/// The kinds WittyPlay's agreement covers: a console's logo, which it downloads by itself, and a
/// game studio's, which an administrator may search for and choose.
pub const BRAND_LOGO_KINDS: &[&str] = &[LOGO_CONSOLE, LOGO_GAME_STUDIO];

/// The tables the service keeps its rows in. The module registers them among its migrations.
pub const LOGOS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS wittyplay_logos (
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, key TEXT NOT NULL, name TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending', source TEXT NOT NULL DEFAULT '', source_id TEXT NOT NULL DEFAULT '',
  source_url TEXT NOT NULL DEFAULT '', license TEXT NOT NULL DEFAULT '', license_url TEXT NOT NULL DEFAULT '',
  credit TEXT NOT NULL DEFAULT '', file TEXT NOT NULL DEFAULT '', opaque INTEGER NOT NULL DEFAULT 0,
  version INTEGER NOT NULL DEFAULT 0, tried_at INTEGER NOT NULL DEFAULT 0,
  UNIQUE(kind, key));
CREATE TABLE IF NOT EXISTS wittyplay_console_photos (
  console TEXT PRIMARY KEY, none INTEGER NOT NULL DEFAULT 0, at INTEGER NOT NULL DEFAULT 0, file TEXT NOT NULL DEFAULT '',
  credit TEXT NOT NULL DEFAULT '', license TEXT NOT NULL DEFAULT '', license_url TEXT NOT NULL DEFAULT '', page_url TEXT NOT NULL DEFAULT '');";

/// What can go wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogoError {
    /// No such logo, or none to copy.
    NotFound,
    /// Downloading logos needs the owner's agreement first.
    NotAgreed,
    /// Commons has no picture of the console that may be used.
    NoPhoto,
    /// Anything else, in words.
    Other(String),
}

impl std::fmt::Display for LogoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LogoError::NotFound => f.write_str("not found"),
            LogoError::NotAgreed => f.write_str(
                "downloading logos isn't turned on. Turn it on in WittyPlay's settings, Game pictures, after reading what it means",
            ),
            LogoError::NoPhoto => f.write_str("no free picture of this console"),
            LogoError::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for LogoError {}

impl From<rusqlite::Error> for LogoError {
    fn from(e: rusqlite::Error) -> LogoError {
        LogoError::Other(e.to_string())
    }
}

/// One row of the service. `has` says there's a picture to show; anything else is shown as `name`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Logo {
    /// Its row id.
    pub id: i64,
    /// `console` or `gamestudio`.
    pub kind: String,
    /// The name.
    pub name: String,
    /// `pending`, `found`, `none` or `text`.
    pub status: String,
    /// There is a picture to show.
    pub has: bool,
    /// Changes whenever the picture does.
    pub version: i64,
    /// The picture has a background of its own that couldn't be taken off, so all three variants
    /// are the same picture, to be shown on its own plate.
    pub opaque: bool,
    /// Where it came from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// Its page there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_url: String,
    /// Its licence.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub license: String,
    /// Where the licence is stated.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub license_url: String,
    /// Who to credit.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub credit: String,
    #[serde(skip)]
    file: String,
}

/// A picture a source offers for something.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogoCandidate {
    /// The source.
    pub source: String,
    /// Its own id for it.
    pub source_id: String,
    /// What it's of.
    pub name: String,
    /// A short description.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Where the picture is.
    pub image_url: String,
    /// Its page.
    pub page_url: String,
    /// Its licence.
    pub license: String,
    /// Where the licence is stated.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub license_url: String,
    /// Who to credit.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub credit: String,
    /// The name is the name asked about.
    pub exact: bool,
}

/// Finds logos online.
pub trait LogoSource: Send + Sync {
    /// Lists candidates, best first.
    fn find(&self, ctx: &Ctx, kind: &str, name: &str) -> Result<Vec<LogoCandidate>, LogoError>;
    /// Downloads a candidate's picture.
    fn fetch(&self, ctx: &Ctx, c: &LogoCandidate) -> Result<Vec<u8>, LogoError>;
}

/// Whether a kind is one the service knows.
pub fn valid_logo_kind(kind: &str) -> bool {
    kind == LOGO_CONSOLE || kind == LOGO_GAME_STUDIO
}

lazy_re!(LOGO_NOISE_RE, r"[^\p{L}\p{N}]+");
lazy_re!(LOGO_SUFFIX_RE, r"(?-u:\s)+(inc|llc|ltd|limited|corp|corporation|co|gmbh|sa|plc)$");

/// How two spellings of a name are told to be the same.
pub fn brand_key(name: &str) -> String {
    let k = LOGO_NOISE_RE.replace_all(&name.to_lowercase(), " ").trim().to_string();
    LOGO_SUFFIX_RE.replace(&k, "").into_owned()
}

/// Trims and bounds a name that came from a source or a person.
pub fn clean_brand_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| (*c as u32) >= 32 && *c as u32 != 127).collect();
    n.trim().chars().take(120).collect()
}

const LOGO_COLS: &str = "id, kind, name, status, source, source_url, license, license_url, credit, file, opaque, version";

fn scan_logo(r: &Row<'_>) -> rusqlite::Result<Logo> {
    let opaque: i64 = r.get(10)?;
    let mut g = Logo {
        id: r.get(0)?,
        kind: r.get(1)?,
        name: r.get(2)?,
        status: r.get(3)?,
        source: r.get(4)?,
        source_url: r.get(5)?,
        license: r.get(6)?,
        license_url: r.get(7)?,
        credit: r.get(8)?,
        file: r.get(9)?,
        opaque: opaque != 0,
        version: r.get(11)?,
        has: false,
    };
    g.has = g.status == LOGO_FOUND && !g.file.is_empty();
    Ok(g)
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

type Allowed = Arc<dyn Fn() -> bool + Send + Sync>;
type Report = Arc<dyn Fn(i32, Option<&str>) + Send + Sync>;

/// Runs the service.
pub struct Logos {
    db: Arc<Db>,
    dir: PathBuf,
    source: Option<Arc<dyn LogoSource>>,
    allowed: Option<Allowed>,
    report: Option<Report>,
    gap: Duration,
    running: Mutex<bool>,
}

impl Logos {
    /// A service keeping rows in `db` and pictures in `dir`. It looks for nothing until given a
    /// source and told downloads are allowed.
    pub fn new(db: Arc<Db>, dir: impl Into<PathBuf>) -> Logos {
        Logos { db, dir: dir.into(), source: None, allowed: None, report: None, gap: Duration::from_secs(1), running: Mutex::new(false) }
    }

    /// Where downloads come from. None means nowhere.
    pub fn with_source(mut self, s: Arc<dyn LogoSource>) -> Logos {
        self.source = Some(s);
        self
    }

    /// Says whether an administrator has agreed to downloads.
    pub fn with_allowed(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> Logos {
        self.allowed = Some(Arc::new(f));
        self
    }

    /// Tells the server's activity panel how the looking goes: how many are done, and the error
    /// that stopped it, if any.
    pub fn with_report(mut self, f: impl Fn(i32, Option<&str>) + Send + Sync + 'static) -> Logos {
        self.report = Some(Arc::new(f));
        self
    }

    /// The gap between lookups, so a first run asks gently.
    pub fn with_gap(mut self, gap: Duration) -> Logos {
        self.gap = gap;
        self
    }

    /// Whether the background looking is going.
    pub fn is_running(&self) -> bool {
        *self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn query_one(&self, sql: &str, p: impl rusqlite::Params) -> Result<Option<Logo>, LogoError> {
        let c = self.db.lock();
        Ok(c.query_row(sql, p, scan_logo).optional()?)
    }

    /// Reads one row.
    pub fn logo_by_id(&self, id: i64) -> Result<Logo, LogoError> {
        self.query_one(&format!("SELECT {LOGO_COLS} FROM wittyplay_logos WHERE id = ?"), params![id])?.ok_or(LogoError::NotFound)
    }

    /// Reads the row for a name, or `None` if nobody has asked about it.
    pub fn logo_for(&self, kind: &str, name: &str) -> Result<Option<Logo>, LogoError> {
        self.query_one(&format!("SELECT {LOGO_COLS} FROM wittyplay_logos WHERE kind = ? AND key = ?"), params![kind, brand_key(name)])
    }

    /// Makes sure a name has a row, so the service looks for it. This is what other parts of the
    /// server call when they find a console or a game studio. It contacts nobody by itself.
    pub fn ensure_logo(&self, kind: &str, name: &str) -> Result<Logo, LogoError> {
        let name = clean_brand_name(name);
        let key = brand_key(&name);
        if !valid_logo_kind(kind) || key.is_empty() {
            return Err(LogoError::Other("not a name".into()));
        }
        self.db.lock().execute(
            "INSERT INTO wittyplay_logos(kind, key, name) VALUES(?,?,?) ON CONFLICT(kind, key) DO NOTHING",
            params![kind, key, name],
        )?;
        self.logo_for(kind, &name)?.ok_or(LogoError::NotFound)
    }

    /// Starts looking for what's pending, if the owner agreed. It returns at once.
    pub fn kick(self: &Arc<Self>) {
        if self.source.is_none() {
            return;
        }
        {
            let mut r = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if *r {
                return;
            }
            *r = true;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.work(&Ctx::background())));
            if res.is_err() {
                eprintln!("logo service: stopped by a failure");
            }
            *me.running.lock().unwrap_or_else(|e| e.into_inner()) = false;
        });
    }

    /// The looking: one pending console's logo at a time, until none is left, downloads are
    /// switched off, or a source is away.
    pub fn work(&self, ctx: &Ctx) {
        let gap = if self.gap.is_zero() { Duration::from_secs(1) } else { self.gap };
        let (mut done, mut started) = (0, false); // reported only once there's something to do: this wakes after every scan
        let report = |done: i32, started: bool, err: Option<&str>| {
            if let Some(r) = &self.report
                && started
            {
                r(done, err);
            }
        };
        loop {
            // Consoles' logos are looked for by themselves; a game studio's only when an
            // administrator chooses one.
            if !self.allowed.as_ref().is_some_and(|a| a()) {
                report(done, started, None);
                return;
            }
            let Ok(Some(mut g)) = self.query_one(
                &format!("SELECT {LOGO_COLS} FROM wittyplay_logos WHERE status = ? AND kind = ? ORDER BY id LIMIT 1"),
                params![LOGO_PENDING, LOGO_CONSOLE],
            ) else {
                report(done, started, None);
                return;
            };
            started = true;
            if let Err(e) = self.look_for(ctx, &mut g) {
                // The source may be away. Stop here: the next scan or lookup starts again.
                let _ = self.db.lock().execute("UPDATE wittyplay_logos SET tried_at = ? WHERE id = ?", params![now_unix(), g.id]);
                report(done, started, Some(&e.to_string()));
                return;
            }
            done += 1;
            report(done, started, None);
            if ctx.sleep(gap).is_err() {
                return;
            }
        }
    }

    fn look_for(&self, ctx: &Ctx, g: &mut Logo) -> Result<(), LogoError> {
        let ctx = ctx.with_timeout(Duration::from_secs(60));
        let Some(src) = &self.source else { return Ok(()) };
        let cands = src.find(&ctx, &g.kind, &g.name)?;
        for c in cands {
            if !c.exact {
                continue; // close isn't good enough to put on a title by itself: Change offers these
            }
            if self.use_candidate(&ctx, g, &c).is_err() {
                continue;
            }
            return Ok(());
        }
        self.db.lock().execute("UPDATE wittyplay_logos SET status = ?, tried_at = ? WHERE id = ?", params![LOGO_NONE, now_unix(), g.id])?;
        Ok(())
    }

    /// Lists what a source has for a logo, for someone choosing by hand.
    pub fn candidates(&self, ctx: &Ctx, g: &Logo, query: &str) -> Result<Vec<LogoCandidate>, LogoError> {
        if !self.search_allowed(&g.kind) {
            return Err(LogoError::NotAgreed);
        }
        let Some(src) = &self.source else { return Ok(Vec::new()) };
        let mut q = clean_brand_name(query);
        if q.is_empty() {
            q = g.name.clone();
        }
        src.find(ctx, &g.kind, &q)
    }

    /// Says an administrator may search a source for this kind of logo: under the app-wide
    /// agreement, or WittyPlay's for its brand kinds.
    pub fn search_allowed(&self, kind: &str) -> bool {
        self.allowed.as_ref().is_some_and(|a| a()) && (kind == LOGO_CONSOLE || kind == LOGO_GAME_STUDIO)
    }

    /// Lists the logos of one kind already downloaded here (not uploaded), to reuse for another
    /// name without asking a source again: a console's logo for its other name, say.
    pub fn downloaded(&self, kind: &str, except: i64) -> Result<Vec<Logo>, LogoError> {
        let c = self.db.lock();
        let mut st = c.prepare(&format!("SELECT {LOGO_COLS} FROM wittyplay_logos WHERE kind = ? AND status = ? AND source NOT IN ('you', '') AND id <> ? ORDER BY name COLLATE NOCASE LIMIT 200"))?;
        let rows = st.query_map(params![kind, LOGO_FOUND, except], scan_logo)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Makes another downloaded logo of the same kind this one too, with its source, licence and
    /// credit, so the credits still say where it came from.
    pub fn copy_from(&self, g: &mut Logo, from_id: i64) -> Result<Logo, LogoError> {
        if !self.search_allowed(&g.kind) {
            return Err(LogoError::NotAgreed);
        }
        let from = self.logo_by_id(from_id).map_err(|_| LogoError::NotFound)?;
        if from.id == g.id || from.kind != g.kind || !from.has || from.source == "you" || from.source.is_empty() {
            return Err(LogoError::NotFound);
        }
        let b = std::fs::read(self.path_for(&from.file, "original")).map_err(|_| LogoError::NotFound)?;
        let c = LogoCandidate {
            source: from.source.clone(),
            source_id: format!("copy:{}", from.id),
            page_url: from.source_url.clone(),
            license: from.license.clone(),
            license_url: from.license_url.clone(),
            credit: from.credit.clone(),
            ..Default::default()
        };
        self.store(g, &b, &c)?;
        self.logo_by_id(g.id)
    }

    /// Downloads a candidate and makes it this logo. The candidate comes from the browser, so only
    /// a fresh answer from the source is believed: a page must not be able to make the server
    /// fetch an address of its choosing, or claim a licence.
    pub fn pick(&self, ctx: &Ctx, g: &mut Logo, query: &str, source_id: &str) -> Result<Logo, LogoError> {
        let cands = self.candidates(ctx, g, query)?;
        for c in cands {
            if c.source_id == source_id {
                self.use_candidate(ctx, g, &c)?;
                return self.logo_by_id(g.id);
            }
        }
        Err(LogoError::NotFound)
    }

    fn use_candidate(&self, ctx: &Ctx, g: &mut Logo, c: &LogoCandidate) -> Result<(), LogoError> {
        let Some(src) = &self.source else { return Err(LogoError::NotFound) };
        let b = src.fetch(ctx, c)?;
        self.store(g, &b, c)
    }

    /// Makes a picture from the owner this logo.
    pub fn upload(&self, g: &mut Logo, b: &[u8]) -> Result<Logo, LogoError> {
        self.store(g, b, &LogoCandidate { source: "you".into(), credit: "Uploaded by this server's owner".into(), ..Default::default() })?;
        self.logo_by_id(g.id)
    }

    /// Handles "use the name alone" (`text`) and "look again" (`pending`).
    pub fn set_logo_status(self: &Arc<Self>, g: &Logo, status: &str) -> Result<Logo, LogoError> {
        if status != LOGO_TEXT && status != LOGO_PENDING {
            return Err(LogoError::Other("status must be text or pending".into()));
        }
        self.remove_files(&g.file);
        self.db.lock().execute(
            "UPDATE wittyplay_logos SET status = ?, file = '', source = '', source_id = '', source_url = '', license = '', license_url = '', credit = '', opaque = 0, tried_at = 0, version = version + 1 WHERE id = ?",
            params![status, g.id],
        )?;
        if status == LOGO_PENDING {
            self.kick();
        }
        self.logo_by_id(g.id)
    }

    fn store(&self, g: &mut Logo, b: &[u8], c: &LogoCandidate) -> Result<(), LogoError> {
        let set = make_logo_variants(b).map_err(LogoError::Other)?;
        std::fs::create_dir_all(&self.dir).map_err(|e| LogoError::Other(e.to_string()))?;
        let version = g.version + 1;
        let file = format!("{}-{}", g.id, version); // the name is ours alone: nothing from a source is in it
        for (v, data) in [("original", &set.original), ("white", &set.white), ("dark", &set.dark)] {
            self.write_whole(&self.path_for(&file, v), data).map_err(|e| LogoError::Other(e.to_string()))?;
        }
        let old = g.file.clone();
        self.db.lock().execute(
            "UPDATE wittyplay_logos SET status = ?, source = ?, source_id = ?, source_url = ?, license = ?, license_url = ?, credit = ?, file = ?, opaque = ?, version = ?, tried_at = ? WHERE id = ?",
            params![LOGO_FOUND, c.source, c.source_id, c.page_url, c.license, c.license_url, c.credit, file, set.opaque as i64, version, now_unix(), g.id],
        )?;
        self.remove_files(&old);
        g.version = version;
        g.file = file;
        Ok(())
    }

    /// Writes a file whole, through a temporary one beside it, so a reader never sees half.
    fn write_whole(&self, to: &Path, data: &[u8]) -> std::io::Result<()> {
        let tmp = self.dir.join(format!("tmp-{}-{}", std::process::id(), TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let r = std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, to));
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r
    }

    fn path_for(&self, file: &str, variant: &str) -> PathBuf {
        self.dir.join(format!("{file}-{variant}.png"))
    }

    fn remove_files(&self, file: &str) {
        if file.is_empty() {
            return;
        }
        for v in ["original", "white", "dark"] {
            let _ = std::fs::remove_file(self.path_for(file, v));
        }
    }

    /// Where a variant (`white`, `dark` or `original`; anything else is the original) of a logo
    /// is, or `None`.
    pub fn image_path(&self, g: &Logo, variant: &str) -> Option<PathBuf> {
        if !g.has {
            return None;
        }
        let variant = if matches!(variant, "white" | "dark" | "original") { variant } else { "original" };
        Some(self.path_for(&g.file, variant))
    }

    /// Told an administrator agreed to downloads: a row for each console name given, and consoles
    /// given up on before are looked for again.
    pub fn agreed(self: &Arc<Self>, console_names: &[String]) -> Result<(), LogoError> {
        for n in console_names {
            if n.trim().is_empty() {
                continue;
            }
            self.ensure_logo(LOGO_CONSOLE, n)?;
        }
        self.db.lock().execute(
            "UPDATE wittyplay_logos SET status = ?, tried_at = 0 WHERE status = ? AND kind = ?",
            params![LOGO_PENDING, LOGO_NONE, LOGO_CONSOLE],
        )?;
        self.kick();
        Ok(())
    }

    /// Drops every logo of a kind that was downloaded ("" for every kind), files and all, and says
    /// how many. Each is looked for again, as on a new server. A logo an administrator uploaded is
    /// theirs, and stays, as does their choice of the name alone.
    pub fn forget_downloaded_kind(&self, kind: &str) -> Result<usize, LogoError> {
        let only = if kind.is_empty() { "" } else { " AND kind = ?" };
        let mut args: Vec<String> = vec![LOGO_FOUND.to_string()];
        if !kind.is_empty() {
            args.push(kind.to_string());
        }
        let gone: Vec<String> = {
            let c = self.db.lock();
            let mut st = c.prepare(&format!("SELECT file FROM wittyplay_logos WHERE status = ? AND source <> 'you'{only}"))?;
            let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for f in &gone {
            self.remove_files(f);
        }
        let mut upd: Vec<String> = vec![LOGO_PENDING.to_string()];
        upd.extend(args);
        self.db.lock().execute(
            &format!("UPDATE wittyplay_logos SET status = ?, file = '', source = '', source_id = '', source_url = '', license = '', license_url = '', credit = '', opaque = 0, version = version + 1 WHERE status = ? AND source <> 'you'{only}"),
            rusqlite::params_from_iter(upd.iter()),
        )?;
        Ok(gone.len())
    }
}

/// A logo's three kept pictures.
pub struct LogoVariants {
    /// The picture as kept.
    pub original: Vec<u8>,
    /// The logo painted white.
    pub white: Vec<u8>,
    /// The logo painted dark.
    pub dark: Vec<u8>,
    /// The picture has a background of its own that couldn't be taken off.
    pub opaque: bool,
}

/// Reads a picture from anywhere and writes it again from its pixels as PNG, so nothing but pixels
/// survives: no metadata, no trailing data, no script.
pub fn make_logo_variants(b: &[u8]) -> Result<LogoVariants, String> {
    // Image decoders see whatever was downloaded.
    match std::panic::catch_unwind(|| make_variants(b)) {
        Ok(r) => r,
        Err(_) => Err("could not read this picture".into()),
    }
}

fn make_variants(b: &[u8]) -> Result<LogoVariants, String> {
    const NOT_A_PICTURE: &str = "use a PNG, JPEG, WebP or GIF picture";
    if b.len() > MAX_LOGO_BYTES {
        return Err("the picture is too big: the limit is 8 MB".into());
    }
    let reader = || ImageReader::new(Cursor::new(b)).with_guessed_format().map_err(|_| NOT_A_PICTURE.to_string());
    let (w, h) = reader()?.into_dimensions().map_err(|_| NOT_A_PICTURE.to_string())?;
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_LOGO_PIXELS {
        return Err("the picture is too big".into());
    }
    let mut rd = reader()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(MAX_LOGO_PIXELS * 8);
    rd.limits(limits);
    let src = rd.decode().map_err(|_| "this picture couldn't be read".to_string())?;
    let mut full = src.to_rgba8();
    let (mut matte, opaque) = logo_matte(&full);
    if !opaque {
        // Trim the empty margin, so logos line up on a card by what can be seen.
        if let Some((x0, y0, x1, y1)) = alpha_bounds(&matte) {
            full = image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image();
            matte = image::imageops::crop_imm(&matte, x0, y0, x1 - x0, y1 - y0).to_image();
        }
    }
    let (full, matte) = fit_logo(full, matte);
    let (white, dark) =
        if opaque { (full.clone(), full.clone()) } else { (paint_matte(&matte, [255, 255, 255]), paint_matte(&matte, [16, 18, 24])) };
    Ok(LogoVariants { original: encode_png(&full)?, white: encode_png(&white)?, dark: encode_png(&dark)?, opaque })
}

fn encode_png(m: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    PngEncoder::new_with_quality(&mut buf, CompressionType::Best, FilterType::Adaptive)
        .write_image(m.as_raw(), m.width(), m.height(), ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

fn lum(c: &Rgba<u8>) -> f64 {
    (0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64) / 255.0
}

fn color_dist(a: &Rgba<u8>, b: &Rgba<u8>) -> f64 {
    let d = |i: usize| (a[i] as f64 - b[i] as f64).abs();
    (d(0) + d(1) + d(2)) / (3.0 * 255.0)
}

/// Works out which pixels are the logo, for painting it in one colour.
///
/// - A transparent background goes by its transparency. If what's left is in two clearly different
///   tones (a dark shield with light letters), the larger tone becomes the logo and the smaller is
///   cut out of it, so the letters stay readable once everything is one colour.
/// - A plain background (all four corners alike) goes by how far each pixel is from it.
/// - Anything else, such as a photo, can't be cut out: `opaque` is true and the picture stays as
///   it is, to sit on a plate of its own.
fn logo_matte(m: &RgbaImage) -> (GrayImage, bool) {
    let (w, h) = (m.width(), m.height());
    let mut matte = GrayImage::new(w, h);
    let see = m.pixels().filter(|p| p[3] < 250).count();
    if see * 50 >= (w * h) as usize {
        // at least 2% can be seen through
        let (mut dark, mut light) = (0usize, 0usize);
        for p in m.pixels() {
            if p[3] > 128 {
                if lum(p) < 0.5 {
                    dark += 1;
                } else {
                    light += 1;
                }
            }
        }
        let solid = dark + light;
        let two_tone = solid > 0 && dark.min(light) * 100 >= solid * 8;
        let (major, minor) = if light > dark { (1.0, 0.0) } else { (0.0, 1.0) };
        for (x, y, p) in m.enumerate_pixels() {
            let mut a = p[3] as f64;
            if two_tone {
                let d = (lum(p) - minor) / (major - minor);
                a *= (d * 1.6 - 0.1).clamp(0.0, 1.0);
            }
            matte.put_pixel(x, y, Luma([a as u8]));
        }
        return (matte, false);
    }
    let corners = [*m.get_pixel(0, 0), *m.get_pixel(w - 1, 0), *m.get_pixel(0, h - 1), *m.get_pixel(w - 1, h - 1)];
    let bg = corners[0];
    for c in &corners[1..] {
        if color_dist(&bg, c) > 0.08 {
            return (matte, true);
        }
    }
    for (x, y, p) in m.enumerate_pixels() {
        matte.put_pixel(x, y, Luma([(((color_dist(p, &bg) - 0.06) * 3.0).clamp(0.0, 1.0) * 255.0) as u8]));
    }
    (matte, false)
}

/// The box (x0, y0, x1, y1) round everything with an alpha above 8, or `None`.
fn alpha_bounds(m: &GrayImage) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for (x, y, p) in m.enumerate_pixels() {
        if p[0] > 8 {
            b = Some(match b {
                None => (x, y, x + 1, y + 1),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)),
            });
        }
    }
    b
}

fn fit_logo(m: RgbaImage, matte: GrayImage) -> (RgbaImage, GrayImage) {
    let (w, h) = (m.width(), m.height());
    if w <= LOGO_WIDTH {
        return (m, matte);
    }
    let nh = ((h as u64 * LOGO_WIDTH as u64 / w as u64) as u32).max(1);
    (image::imageops::resize(&m, LOGO_WIDTH, nh, Resize::CatmullRom), image::imageops::resize(&matte, LOGO_WIDTH, nh, Resize::CatmullRom))
}

fn paint_matte(m: &GrayImage, c: [u8; 3]) -> RgbaImage {
    let mut out = RgbaImage::new(m.width(), m.height());
    for (x, y, p) in m.enumerate_pixels() {
        out.put_pixel(x, y, Rgba([c[0], c[1], c[2], p[0]]));
    }
    out
}
