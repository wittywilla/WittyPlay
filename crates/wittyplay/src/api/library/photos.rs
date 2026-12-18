// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Console photos for WittyPlay's Consoles tab (Go's api/consolephotos.go): a picture of each
//! console's hardware from Wikimedia Commons (by its Wikidata entity), fetched once and kept,
//! never linked from the browser, with its author and licence to show beside it. They are off until
//! an administrator opts in, having been told what is fetched, from where and under which licences,
//! and nothing is asked of Wikimedia before that, or while Wikidata may not be asked. Turning them
//! off deletes every photo kept. With none, the app draws the console's own mark.
//!
//! A photo's plain background (most are shot on white) is taken away, once, when it's first shown
//! (`cut_out`, kept beside it as `<id>.cut<version>.png`), unless an administrator turned that off;
//! the credit then says "background removed", as the licences ask for changes to be noted.

use super::{BASE, serve_picture};
use crate::api::AppState;
use crate::app::App;
use crate::brand::console_logo_name_of;
use crate::web::{Done, Fail, Who, body, done};
use bytes::Bytes;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use witty::web::{IntoResponse, Path, Response, Router, get, put};
use witty::{Cx, Problem};
use wittyplay_meta::Ctx;
use wittyplay_meta::logos::console_photos::{console_photo_variants, photo_variant_of};
use wittyplay_meta::logos::{LogoCandidate, LogoError, LogoSource};

/// The opt-in to console photos: the version of the notice agreed to ("" or "0" for none).
const CFG_CONSOLE_PHOTOS: &str = "consolePhotos";
/// When it was last changed (seconds).
const CFG_CONSOLE_PHOTOS_AT: &str = "consolePhotosAt";
/// The version of the notice.
const CONSOLE_PHOTOS_VERSION: &str = "1";
/// "0" when an administrator wants the photos as they were downloaded.
const CFG_CONSOLE_PHOTO_CUTOUT: &str = "consolePhotoCutout";
/// Each console's chosen version, by console id.
const CFG_CONSOLE_PHOTO_VARIANTS: &str = "consolePhotoVariants";
/// The consoles whose usual names stay whichever version is chosen, by id.
const CFG_CONSOLE_NAMES_KEPT: &str = "consoleNamesKept";
/// The cut-out's version: raised when it cuts differently.
const CUTOUT_VERSION: &str = "3";
/// Whether Wikidata may be asked (on unless turned off).
const CFG_WIKIDATA: &str = "wikidata";

/// How long a console with no free picture is left before Commons is asked again.
const CONSOLE_PHOTO_RETRY_SECS: i64 = 7 * 24 * 3600;

/// What an administrator is told before opting in: what is fetched, from where, and under which
/// licences. Every app shows these same words beside the switch.
pub const CONSOLE_PHOTO_NOTICE: &str = "Off until you turn it on. Then this server sends each console's name to Wikidata (www.wikidata.org) and downloads one photo of its hardware from Wikimedia Commons (commons.wikimedia.org), once, for the Consoles page. Only freely licensed photos are used (Creative Commons or public domain), each shown with its author and licence. Turning it off deletes them.";

/// Finds a console's picture; a fake in tests.
pub trait PhotoSource: Send + Sync {
    /// The picture of a console, for a version of it.
    fn console_photo(&self, ctx: &Ctx, console: &str, name: &str, variant: &str) -> Result<LogoCandidate, LogoError>;
    /// Downloads it.
    fn fetch(&self, ctx: &Ctx, c: &LogoCandidate) -> Result<Vec<u8>, LogoError>;
}

impl PhotoSource for wittyplay_meta::logos::wikimedia::WikimediaLogos {
    fn console_photo(&self, ctx: &Ctx, console: &str, name: &str, variant: &str) -> Result<LogoCandidate, LogoError> {
        wittyplay_meta::logos::wikimedia::WikimediaLogos::console_photo(self, ctx, console, name, variant)
    }

    fn fetch(&self, ctx: &Ctx, c: &LogoCandidate) -> Result<Vec<u8>, LogoError> {
        LogoSource::fetch(self, ctx, c)
    }
}

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/console-photos/{id}", get(photo))
        .route("/console-photos/{id}/image", get(photo_image))
        .route("/console-photos/{id}/variant", put(photo_variant_put))
        .route("/games/console-photos", get(photos_get).put(photos_put))
}

/// A console id: lower case letters and digits, `_` and `-`, at most 48.
pub fn is_console_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 48
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// What is kept beside a picture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhotoFacts {
    /// There is no free picture.
    pub none: bool,
    /// When it was found (seconds).
    pub at: i64,
    /// Its Commons file.
    pub file: String,
    /// Who to credit.
    pub credit: String,
    /// Its licence.
    pub license: String,
    /// Where the licence is stated.
    pub license_url: String,
    /// Its page.
    pub page_url: String,
}

fn db_fail(e: rusqlite::Error) -> Fail {
    Fail::failed("WittyPlay can't read that", e)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn photo_dir(app: &App) -> PathBuf {
    app.dir.clone().unwrap_or_default().join("console-photos")
}

fn photo_path(app: &App, id: &str) -> PathBuf {
    photo_dir(app).join(format!("{id}.img"))
}

/// Writes a file whole or not at all.
pub fn write_file_atomic(path: &std::path::Path, b: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, b)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn config_text(app: &App, key: &str) -> Option<String> {
    app.config::<Value>(key).ok().flatten().and_then(|v| match v {
        Value::String(s) => Some(s),
        _ => None,
    })
}

/// Whether the photos' plain background is taken away (on unless turned off).
pub fn cutout_on(app: &App) -> bool {
    config_text(app, CFG_CONSOLE_PHOTO_CUTOUT).as_deref() != Some("0")
}

/// An administrator opted in to console photos.
pub fn photos_on(app: &App) -> bool {
    config_text(app, CFG_CONSOLE_PHOTOS).as_deref() == Some(CONSOLE_PHOTOS_VERSION)
}

/// Whether Wikidata may be asked.
pub fn wikidata_on(app: &App) -> bool {
    app.config::<bool>(CFG_WIKIDATA).ok().flatten().unwrap_or(true)
}

/// Says whether Wikimedia may be asked now.
fn photo_allowed(app: &App) -> bool {
    photos_on(app) && wikidata_on(app)
}

/// The version of a console whose photo is shown (`None` for a console with no versions).
fn photo_variant(app: &App, id: &str) -> Option<wittyplay_meta::logos::console_photos::PhotoVariant> {
    let chosen: BTreeMap<String, String> = app.config(CFG_CONSOLE_PHOTO_VARIANTS).ok().flatten().unwrap_or_default();
    photo_variant_of(id, chosen.get(id).map_or("", String::as_str))
}

/// Whether the consoles' usual names are kept whichever version is chosen.
fn names_kept(app: &App, id: &str) -> bool {
    let kept: BTreeMap<String, bool> = app.config(CFG_CONSOLE_NAMES_KEPT).ok().flatten().unwrap_or_default();
    kept.get(id).copied().unwrap_or(false)
}

/// Two Commons file names are the same file (spaces and underscores are alike).
fn same_file(a: &str, b: &str) -> bool {
    let n = |s: &str| s.strip_prefix("File:").unwrap_or(s).replace('_', " ").to_lowercase();
    n(a) == n(b)
}

/// A JPEG, PNG or WebP, by its first bytes (what Commons' thumbnails are).
fn is_photo(b: &[u8]) -> bool {
    matches!(super::image_type(b), Some("image/jpeg" | "image/png" | "image/webp"))
}

fn read_photo(app: &App, id: &str) -> Result<Option<PhotoFacts>, Fail> {
    let db = app.db()?;
    let row = db
        .lock()
        .query_row(
            "SELECT none, at, file, credit, license, license_url, page_url FROM wittyplay_console_photos WHERE console = ?",
            [id],
            |r| {
                Ok(PhotoFacts {
                    none: r.get::<_, i64>(0)? != 0,
                    at: r.get(1)?,
                    file: r.get(2)?,
                    credit: r.get(3)?,
                    license: r.get(4)?,
                    license_url: r.get(5)?,
                    page_url: r.get(6)?,
                })
            },
        )
        .optional()
        .map_err(db_fail)?;
    Ok(row.filter(|f| f.none || photo_path(app, id).exists()))
}

fn write_photo(app: &App, id: &str, f: &PhotoFacts, body: Option<&[u8]>) -> Result<(), Fail> {
    if let Some(b) = body {
        write_file_atomic(&photo_path(app, id), b).map_err(|e| Fail::failed("WittyPlay can't keep that", e))?;
    }
    let db = app.db()?;
    db.lock()
        .execute(
            "INSERT INTO wittyplay_console_photos(console, none, at, file, credit, license, license_url, page_url) VALUES(?,?,?,?,?,?,?,?)
             ON CONFLICT(console) DO UPDATE SET none = excluded.none, at = excluded.at, file = excluded.file, credit = excluded.credit,
             license = excluded.license, license_url = excluded.license_url, page_url = excluded.page_url",
            params![id, f.none as i64, f.at, f.file, f.credit, f.license, f.license_url, f.page_url],
        )
        .map_err(|e| Fail::failed("WittyPlay can't keep that", e))?;
    Ok(())
}

/// The file to serve for a console's photo with its background taken away, made the first time it's
/// asked for and kept beside the photo; or the photo itself, and false, when it has no plain
/// background to take. Either answer is kept until the photo is downloaded again.
pub fn cut_photo(app: &App, id: &str) -> (PathBuf, bool) {
    let src = photo_path(app, id);
    let Ok(si) = std::fs::metadata(&src).and_then(|m| m.modified()) else { return (src, false) };
    let cut = photo_dir(app).join(format!("{id}.cut{CUTOUT_VERSION}.png"));
    let none = photo_dir(app).join(format!("{id}.cut{CUTOUT_VERSION}.none"));
    let fresh = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t >= si);
    if fresh(&cut) {
        return (cut, true);
    }
    if fresh(&none) {
        return (src, false);
    }
    let Ok(body) = std::fs::read(&src) else { return (src, false) };
    match wittyplay_meta::logos::cut_out(&body) {
        Ok(Some(out)) if write_file_atomic(&cut, &out).is_ok() => (cut, true),
        Ok(Some(_)) => (src, false),
        _ => {
            let _ = write_file_atomic(&none, &[]);
            (src, false)
        }
    }
}

/// The console's picture's facts, asking Commons when there are none yet (and it may), or `None`
/// for none. Off, there are none. A photo kept of another version than the one chosen is fetched
/// again.
pub async fn console_photo(app: &App, id: &str) -> Result<Option<PhotoFacts>, Fail> {
    if !photos_on(app) {
        return Ok(None);
    }
    let kept = read_photo(app, id)?;
    let v = photo_variant(app, id);
    let same = |f: &PhotoFacts| v.as_ref().is_none_or(|v| same_file(&f.file, v.file));
    if let Some(f) = &kept {
        if !f.none && same(f) {
            return Ok(kept);
        }
        if f.none && same(f) && now() - f.at < CONSOLE_PHOTO_RETRY_SECS {
            return Ok(None);
        }
    }
    if !photo_allowed(app) {
        return Ok(None);
    }
    let src = app.photo_source();
    let (cid, name, variant) = (id.to_string(), console_logo_name_of(id), v.as_ref().map_or(String::new(), |v| v.id.to_string()));
    let got = tokio::task::spawn_blocking(move || {
        let ctx = Ctx::background().with_timeout(Duration::from_secs(30));
        match src.console_photo(&ctx, &cid, &name, &variant) {
            Ok(c) => src.fetch(&ctx, &c).map(|b| Some((c, b))),
            Err(LogoError::NoPhoto) => Ok(None),
            Err(e) => Err(e),
        }
    })
    .await
    .map_err(|e| Fail::failed("WittyPlay can't look that up", e))?;
    match got {
        Ok(None) => {
            write_photo(
                app,
                id,
                &PhotoFacts { none: true, at: now(), file: v.map_or(String::new(), |v| v.file.to_string()), ..Default::default() },
                None,
            )?;
            Ok(None)
        }
        Err(_) => Ok(None), // offline, or Wikimedia busy: asked again next time
        Ok(Some((c, body))) => {
            if body.is_empty() || !is_photo(&body) {
                return Ok(None);
            }
            let f = PhotoFacts {
                at: now(),
                file: c.source_id,
                credit: c.credit,
                license: c.license,
                license_url: c.license_url,
                page_url: c.page_url,
                none: false,
            };
            write_photo(app, id, &f, Some(&body))?;
            Ok(Some(f))
        }
    }
}

fn check_id(id: &str) -> Result<(), Fail> {
    if is_console_id(id) { Ok(()) } else { Err(Fail::bad("bad console")) }
}

/// GET /console-photos/{id}: the picture's address and credit, or 404.
pub async fn do_photo(app: &App, id: &str) -> Done {
    check_id(id)?;
    let Some(f) = console_photo(app, id).await? else { return Err(Fail::not_found("no picture of this console")) };
    let cut = cutout_on(app) && cut_photo(app, id).1;
    let mut out = Map::new();
    let at36 = to_base36(f.at);
    out.insert(
        "imageUrl".into(),
        json!(format!("{BASE}/console-photos/{id}/image?v={at36}&cut={}", if cut { CUTOUT_VERSION } else { "0" })),
    );
    out.insert("credit".into(), json!(f.credit));
    out.insert("license".into(), json!(f.license));
    out.insert("licenseUrl".into(), json!(f.license_url));
    out.insert("pageUrl".into(), json!(f.page_url));
    out.insert("source".into(), json!("Wikimedia Commons"));
    out.insert("changed".into(), json!(if cut { "background removed" } else { "" }));
    if let Some(v) = photo_variant(app, id) {
        out.insert("variant".into(), json!(v.id));
        out.insert("variants".into(), json!(console_photo_variants(id)));
        out.insert("keepNames".into(), json!(names_kept(app, id)));
    }
    Ok((200, Value::Object(out)))
}

fn to_base36(mut n: i64) -> String {
    if n <= 0 {
        return "0".into();
    }
    let mut d = Vec::new();
    while n > 0 {
        d.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
    }
    d.reverse();
    String::from_utf8(d).unwrap_or_default()
}

#[derive(Deserialize, Default)]
struct VariantPut {
    variant: Option<String>,
    #[serde(rename = "keepNames")]
    keep_names: Option<bool>,
}

/// PUT /console-photos/{id}/variant {variant?, keepNames?}: which version of a console its photo
/// shows (and, unless its usual names are kept, what it's called); the photo of that one is fetched
/// (or a kept one used) and answered as GET does. Administrators.
pub async fn do_photo_variant(app: &App, who: &Who, id: &str, raw: &[u8]) -> Done {
    who.admin_only()?;
    let say = || Fail::bad("Say {variant: <one of the console's versions>}, or {keepNames: true or false}.");
    let b: VariantPut = body(raw, 1 << 20).map_err(|_| say())?;
    if !is_console_id(id) || (b.variant.is_none() && b.keep_names.is_none()) || console_photo_variants(id).is_empty() {
        return Err(say());
    }
    if let Some(v) = &b.variant {
        if !console_photo_variants(id).iter().any(|x| x.id == v) {
            return Err(Fail::bad("This console has no version called that."));
        }
        let mut chosen: BTreeMap<String, String> = app.config(CFG_CONSOLE_PHOTO_VARIANTS)?.unwrap_or_default();
        chosen.insert(id.to_string(), v.clone());
        app.set_config(CFG_CONSOLE_PHOTO_VARIANTS, Some(&chosen))?;
        tracing::info!(cat = "games", console = id, variant = v.as_str(), by = who.id, "wittyplay: console photo version");
    }
    if let Some(k) = b.keep_names {
        let mut kept: BTreeMap<String, bool> = app.config(CFG_CONSOLE_NAMES_KEPT)?.unwrap_or_default();
        if k {
            kept.insert(id.to_string(), true);
        } else {
            kept.remove(id);
        }
        app.set_config(CFG_CONSOLE_NAMES_KEPT, Some(&kept))?;
        tracing::info!(cat = "games", console = id, keep_usual = k, by = who.id, "wittyplay: console names");
    }
    do_photo(app, id).await
}

/// GET /console-photos/{id}/image: where the picture is (with its background taken away when that
/// is on), or 404.
pub fn do_photo_image(app: &App, id: &str) -> Result<PathBuf, Fail> {
    check_id(id)?;
    let none = || Fail::not_found("no picture of this console");
    match read_photo(app, id)? {
        Some(f) if !f.none && photos_on(app) => {}
        _ => return Err(none()),
    }
    Ok(if cutout_on(app) { cut_photo(app, id).0 } else { photo_path(app, id) })
}

/// Deletes every console photo kept, and what was kept about them.
pub fn forget_console_photos(app: &App) -> Result<usize, Fail> {
    let db = app.db()?;
    let n: i64 = db.lock().query_row("SELECT COUNT(*) FROM wittyplay_console_photos WHERE none = 0", [], |r| r.get(0)).map_err(db_fail)?;
    db.lock().execute("DELETE FROM wittyplay_console_photos", []).map_err(db_fail)?;
    let _ = std::fs::remove_dir_all(photo_dir(app));
    Ok(n as usize)
}

/// The opt-in, with the notice to show beside its switch.
pub fn photos_state(app: &App) -> Value {
    let at = app.config::<i64>(CFG_CONSOLE_PHOTOS_AT).ok().flatten().unwrap_or(0);
    json!({"enabled": photos_on(app), "cutout": cutout_on(app), "notice": CONSOLE_PHOTO_NOTICE, "source": "Wikimedia Commons", "changedAt": at, "wikidata": wikidata_on(app)})
}

/// Turns console photos on or off; off deletes the photos kept.
pub fn set_console_photos(app: &App, on: bool, by: i64) -> Result<(), Fail> {
    app.set_config(CFG_CONSOLE_PHOTOS, Some(&(if on { CONSOLE_PHOTOS_VERSION } else { "0" }).to_string()))?;
    app.set_config(CFG_CONSOLE_PHOTOS_AT, Some(&now()))?;
    let removed = if on { 0 } else { forget_console_photos(app)? };
    tracing::info!(cat = "games", on, removed, by, "wittyplay: console photos");
    Ok(())
}

#[derive(Deserialize, Default)]
struct PhotosPut {
    enabled: Option<bool>,
    cutout: Option<bool>,
}

/// PUT /games/console-photos {enabled?, cutout?}: the administrator's opt-in, having been shown the
/// notice, and whether the photos' plain backgrounds are taken away.
pub fn do_photos_put(app: &App, who: &Who, raw: &[u8]) -> Done {
    who.admin_only()?;
    let say = || Fail::bad("Say {enabled: true} or {enabled: false}, or {cutout: true} or {cutout: false}.");
    let b: PhotosPut = body(raw, 1 << 20).map_err(|_| say())?;
    if b.enabled.is_none() && b.cutout.is_none() {
        return Err(say());
    }
    if let Some(c) = b.cutout {
        app.set_config(CFG_CONSOLE_PHOTO_CUTOUT, Some(&(if c { "1" } else { "0" }).to_string()))?;
        tracing::info!(cat = "games", removed = c, by = who.id, "wittyplay: console photo backgrounds");
    }
    if let Some(e) = b.enabled {
        set_console_photos(app, e, who.id)?;
    }
    Ok((200, photos_state(app)))
}

async fn photo(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Who::of(&cx)?;
    Ok(done(do_photo(&app, &id).await))
}

async fn photo_image(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Who::of(&cx)?;
    Ok(match do_photo_image(&app, &id) {
        Ok(p) => serve_picture(&p, "private, max-age=604800"),
        Err(f) => f.into_response(),
    })
}

async fn photo_variant_put(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    Ok(done(do_photo_variant(&app, &who, &id, &raw).await))
}

async fn photos_get(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    Who::of(&cx)?;
    Ok(done(Ok((200, self::photos_state(&app)))))
}

async fn photos_put(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    Ok(done(do_photos_put(&app, &who, &raw)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A fake Commons: one console has a picture, one has none, and it counts how often it's asked.
    struct Fake {
        asked: Mutex<Vec<String>>,
    }

    fn png() -> Vec<u8> {
        let mut b = Vec::new();
        let img = image::RgbaImage::from_fn(16, 16, |x, y| {
            if (4..12).contains(&x) && (4..12).contains(&y) { image::Rgba([200, 30, 30, 255]) } else { image::Rgba([255, 255, 255, 255]) }
        });
        img.write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
        b
    }

    impl PhotoSource for Fake {
        fn console_photo(&self, _: &Ctx, console: &str, _: &str, variant: &str) -> Result<LogoCandidate, LogoError> {
            self.asked.lock().unwrap().push(format!("{console}/{variant}"));
            if console == "dc" {
                return Err(LogoError::NoPhoto);
            }
            Ok(LogoCandidate {
                source_id: "File:X.png".into(),
                credit: "Someone".into(),
                license: "CC BY 4.0".into(),
                license_url: "https://example.org/l".into(),
                page_url: "https://example.org/p".into(),
                ..Default::default()
            })
        }

        fn fetch(&self, _: &Ctx, _: &LogoCandidate) -> Result<Vec<u8>, LogoError> {
            Ok(png())
        }
    }

    fn app() -> (tempfile::TempDir, App, Arc<Fake>) {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(Some(d.path().to_path_buf()));
        let f = Arc::new(Fake { asked: Mutex::new(vec![]) });
        a.set_photo_source(f.clone());
        (d, a, f)
    }

    /// Nothing is asked of Commons until an administrator opts in; then a photo is fetched once,
    /// kept, shown with its credit, and deleted when it's turned off
    /// (Go TestConsolePhotosAndBrandLogos, the photo half).
    #[tokio::test]
    async fn console_photos_opt_in_and_keep() {
        let (_d, app, fake) = app();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let plain = Who { id: 2, ..Default::default() };
        assert_eq!(do_photo(&app, "nes").await.unwrap_err().status, 404);
        assert_eq!(do_photo(&app, "Bad Id").await.unwrap_err().message, "bad console");
        assert!(fake.asked.lock().unwrap().is_empty(), "off: nothing asked");
        assert_eq!(do_photos_put(&app, &plain, br#"{"enabled":true}"#).unwrap_err().status, 403);
        assert_eq!(do_photos_put(&app, &admin, b"{}").unwrap_err().status, 400);
        let (_, st) = do_photos_put(&app, &admin, br#"{"enabled":true}"#).unwrap();
        assert_eq!((st["enabled"].clone(), st["cutout"].clone(), st["wikidata"].clone()), (json!(true), json!(true), json!(true)));
        let (_, p) = do_photo(&app, "gb").await.unwrap();
        assert_eq!(
            (p["credit"].clone(), p["license"].clone(), p["source"].clone()),
            (json!("Someone"), json!("CC BY 4.0"), json!("Wikimedia Commons"))
        );
        assert_eq!(p["changed"], "background removed");
        assert!(p["imageUrl"].as_str().unwrap().contains("/console-photos/gb/image?v="));
        do_photo(&app, "gb").await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().iter().filter(|a| a.starts_with("gb/")).count(), 1, "kept, not fetched again");
        let img = do_photo_image(&app, "gb").unwrap();
        assert!(img.to_string_lossy().contains(".cut3.png"));
        // a console with no free picture is remembered for a week
        assert_eq!(do_photo(&app, "dc").await.unwrap_err().status, 404);
        assert_eq!(do_photo(&app, "dc").await.unwrap_err().status, 404);
        assert_eq!(fake.asked.lock().unwrap().iter().filter(|a| a.starts_with("dc/")).count(), 1);
        // the cut-out can be turned off
        do_photos_put(&app, &admin, br#"{"cutout":false}"#).unwrap();
        assert!(do_photo_image(&app, "gb").unwrap().to_string_lossy().ends_with("gb.img"));
        // off deletes what was kept
        let (_, st) = do_photos_put(&app, &admin, br#"{"enabled":false}"#).unwrap();
        assert_eq!(st["enabled"], false);
        assert_eq!(do_photo_image(&app, "gb").unwrap_err().status, 404);
        assert_eq!(read_photo(&app, "gb").unwrap(), None);
    }

    /// Wikidata being off stops the asking even when photos are on.
    #[tokio::test]
    async fn wikidata_off_asks_nobody() {
        let (_d, app, fake) = app();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        do_photos_put(&app, &admin, br#"{"enabled":true}"#).unwrap();
        app.set_config("wikidata", Some(&false)).unwrap();
        assert_eq!(do_photo(&app, "gb").await.unwrap_err().status, 404);
        assert!(fake.asked.lock().unwrap().is_empty());
    }

    /// A console with versions: only its own versions can be chosen, by an administrator.
    #[tokio::test]
    async fn photo_versions() {
        let (_d, app, _f) = app();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let plain = Who { id: 2, ..Default::default() };
        do_photos_put(&app, &admin, br#"{"enabled":true}"#).unwrap();
        let first = console_photo_variants("nes").first().expect("the NES has versions").id;
        assert_eq!(do_photo_variant(&app, &plain, "nes", br#"{"variant":"x"}"#).await.unwrap_err().status, 403);
        assert_eq!(do_photo_variant(&app, &admin, "nes", b"{}").await.unwrap_err().status, 400);
        assert_eq!(
            do_photo_variant(&app, &admin, "nes", br#"{"variant":"nonsense"}"#).await.unwrap_err().message,
            "This console has no version called that."
        );
        let (_, v) =
            do_photo_variant(&app, &admin, "nes", format!(r#"{{"variant":"{first}","keepNames":true}}"#).as_bytes()).await.unwrap();
        assert_eq!((v["variant"].clone(), v["keepNames"].clone()), (json!(first), json!(true)));
        assert!(v["variants"].as_array().unwrap().len() > 1);
        assert_eq!(do_photo_variant(&app, &admin, "gb", br#"{"variant":"x"}"#).await.unwrap_err().status, 400);
    }
}
