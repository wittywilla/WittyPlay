// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's own `.wittyplay`, for the editor and for sharing (Go's api/wittyplay_edit.go). Only an administrator may
//! use these: saving writes in the owner's games folder.
//!
//! | route | |
//! |---|---|
//! | `GET /games/{id}/wittyplay` | the file (or a draft gathered from beside the game), its state |
//! | `GET /games/{id}/wittyplay/picture` | `?name=images/boxfront.png`: one picture in it |
//! | `PUT /games/{id}/wittyplay` | `{doc, images, add, screenshots}`: save |
//! | `GET /games/{id}/wittyplay/download` | the file as an archive, to share |
//! | `POST /games/{id}/wittyplay/import` | a `.wittyplay` as the body: checked, and saved when it is for this dump |
//! | `POST /games/{id}/wittyplay/writeout` | `{overwrite}`: write it out to the standard files beside the game |

use super::AppState;
use crate::api::library::image_type;
use crate::api::library::pictures::{PICTURE_BY_FILE, set_game_picture};
use crate::app::App;
use crate::common::read_json;
use crate::gameitem::{game_number, game_of};
use crate::sidecar::{
    ConvertGame, SidecarState, find_sidecar, identity_for, library_doc, module_version, problems_of, read_sidecar, state_of, verdict_of,
    write_sidecar_file,
};
use crate::web::{Done, Fail, Who, done, first, reply};
use crate::worker::game_base_name;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::SystemTime;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Query, Response, Router, State, StatusCode, get, header, post};
use witty::{Cx, Problem};
use wittyplay_file::{
    ARCHIVE_MEDIA_TYPE, ARTWORK_ROLES, DEVICES, Doc, EXT, HOTKEY_ACTIONS, MAX_FILE, MAX_IMAGE, MAX_PICTURES_PER_ROLE,
    Problem as FileProblem, TARGETS, VERSION, Verdict,
};
use wittyplay_gamefiles::{Found, Options, gather, sidecar_path, write_out};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/{id}/wittyplay", get(get_one).put(put_one))
        .route("/games/{id}/wittyplay/picture", get(picture))
        .route("/games/{id}/wittyplay/download", get(download))
        .route("/games/{id}/wittyplay/import", post(import))
        .route("/games/{id}/wittyplay/writeout", post(writeout))
}

/// The game a route names, with its file.
pub async fn sidecar_game(app: &App, host: &HostClient, id: &str) -> Result<ConvertGame, Fail> {
    let n = game_number(id).ok_or_else(|| Fail::not_found("game not found"))?;
    let g = game_of(host, n, "game not found").await?;
    let row = app.game_row(g.id)?.filter(|r| !r.path.is_empty());
    let Some(r) = row else { return Err(Fail::not_found("this game's file isn't known yet: scan its library first")) };
    Ok(ConvertGame { id: g.id, library: r.library_id, console: r.console, title: r.title, path: r.path.into() })
}

/// What the editor gets.
#[derive(Debug, Serialize)]
struct View {
    exists: bool,
    /// The file's name beside the game.
    name: String,
    /// Not saved yet: gathered from beside the game.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    draft: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<Found>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<SidecarState>,
    #[serde(skip_serializing_if = "String::is_empty")]
    verdict: String,
    doc: Value,
    /// Member name to the address that shows it.
    pictures: BTreeMap<String, String>,
    console: String,
    limits: Value,
    /// The newest version of the format WittyPlay writes.
    version: i64,
    /// The file follows a later version: what WittyPlay doesn't know of it is kept as it is when it's saved.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    newer: bool,
}

fn file_name(p: &FsPath) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// GET /games/{id}/wittyplay: the game's `.wittyplay`, or a draft gathered from beside the game, as the editor shows it.
pub async fn do_get(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    let g = sidecar_game(app, host, id).await?;
    let mut v = View {
        exists: false,
        name: file_name(&sidecar_path(&g.path)),
        draft: false,
        found: None,
        state: state_of(app, g.id),
        verdict: String::new(),
        doc: Value::Null,
        pictures: BTreeMap::new(),
        console: g.console.clone(),
        limits: json!({"maxFile": MAX_FILE, "maxImage": MAX_IMAGE, "artworkRoles": ARTWORK_ROLES, "maxPerRole": MAX_PICTURES_PER_ROLE,
            "targets": TARGETS, "hotkeyActions": HOTKEY_ACTIONS, "devices": DEVICES}),
        version: VERSION,
        newer: false,
    };
    let d = if let Some(p) = find_sidecar(&g.path) {
        v.exists = true;
        v.name = file_name(&p);
        match read_sidecar(&p) {
            Ok(d) => d,
            Err(e) => return Ok((422, json!({"error": e.to_string(), "problems": problems_of(&e), "view": v}))),
        }
    } else {
        let (gathered, found) = gather(&g.path).unwrap_or_else(|_| (None, Found::default()));
        v.draft = true;
        v.found = Some(found);
        library_doc(app, &g, gathered)
    };
    v.newer = d.newer();
    if d.game.is_some() {
        v.verdict = verdict_of(app, &d, g.id, &g.path).as_str().into();
    }
    v.doc = d.to_value();
    for (name, b) in &d.files {
        let address = if v.draft {
            format!("data:{};base64,{}", image_type(b).unwrap_or("application/octet-stream"), STANDARD.encode(b))
        } else {
            format!("{}/games/{id}/wittyplay/picture?name={name}", crate::play::game::ROUTE_BASE)
        };
        v.pictures.insert(name.clone(), address);
    }
    Ok((200, serde_json::to_value(&v).map_err(|e| Fail::failed("the answer could not be written", e))?))
}

/// GET /games/{id}/wittyplay/picture?name=: one picture of the file.
pub async fn do_picture(app: &App, host: &HostClient, who: &Who, id: &str, name: &str) -> Result<Response, Fail> {
    who.admin_only()?;
    let g = sidecar_game(app, host, id).await?;
    let Some(p) = find_sidecar(&g.path) else { return Err(Fail::not_found("no .wittyplay")) };
    let d = read_sidecar(&p).map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?;
    let b = d.files.get(name).filter(|b| image_type(b).is_some()).ok_or_else(|| Fail::not_found("no such picture"))?;
    let h = [
        (header::CONTENT_TYPE, image_type(b).unwrap_or("application/octet-stream")),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    Ok((StatusCode::OK, h, b.clone()).into_response())
}

/// What the editor sends to save.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PutBody {
    doc: Value,
    images: BTreeMap<String, String>,
    add: BTreeMap<String, Vec<String>>,
    screenshots: Vec<String>,
}

fn strip_data_url(s: &str) -> &str {
    match s.strip_prefix("data:").and_then(|_| s.find(',')) {
        Some(i) if i > 0 => &s[i + 1..],
        _ => s,
    }
}

fn picture_refused(where_: &str, role: &str, what: &str) -> Done {
    let error = if role.is_empty() { what.to_string() } else { format!("{role}: {what}") };
    Ok((400, json!({"error": error, "problems": [FileProblem { where_: where_.into(), what: what.into() }]})))
}

/// PUT /games/{id}/wittyplay: the editor's document, with pictures to add. `images` puts a picture as the one shown for
/// a role, `add` puts more after a role's others. Pictures the file has and the document still names are kept, in the
/// order the document lists them (the first shown); the rest are dropped. Everything is checked before the file is
/// written, and the problems come back together.
pub async fn do_put(app: &App, host: &HostClient, who: &Who, id: &str, body: &[u8]) -> Done {
    who.admin_only()?;
    let g = sidecar_game(app, host, id).await?;
    let b: PutBody = read_json(body, MAX_FILE * 4 / 3 + (1 << 20), "this can't be read: is it too large?")?;
    let raw = serde_json::to_vec(&b.doc).map_err(|e| Fail::bad(e.to_string()))?;
    let mut d = match Doc::parse_manifest(&raw) {
        Ok(d) => d,
        Err(e) => return Ok((400, json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    d.files = match find_sidecar(&g.path) {
        Some(p) => read_sidecar(&p).map(|old| old.files).unwrap_or_default(),
        // A draft's pictures came from beside the game (or WittyPlay's own): gather them again.
        None => {
            let (gathered, _) = gather(&g.path).unwrap_or_else(|_| (None, Found::default()));
            library_doc(app, &g, gathered).files
        }
    };
    for (role, data) in &b.images {
        let r = STANDARD
            .decode(strip_data_url(data))
            .map_err(|e| e.to_string())
            .and_then(|raw| d.set_image(role, &raw).map_err(|e| e.to_string()));
        if let Err(e) = r {
            return picture_refused(&format!("game.artwork.{role}"), role, &e);
        }
    }
    for (role, list) in &b.add {
        for data in list {
            let r = STANDARD
                .decode(strip_data_url(data))
                .map_err(|e| e.to_string())
                .and_then(|raw| d.add_image(role, &raw).map_err(|e| e.to_string()));
            if let Err(e) = r {
                return picture_refused(&format!("game.artwork.{role}"), role, &e);
            }
        }
    }
    for data in &b.screenshots {
        let r = STANDARD
            .decode(strip_data_url(data))
            .map_err(|e| e.to_string())
            .and_then(|raw| d.add_screenshot(&raw).map_err(|e| e.to_string()));
        if let Err(e) = r {
            return picture_refused("game.screenshots", "", &e);
        }
    }
    save_sidecar(app, &g, d)
}

/// Writes a document as the game's `.wittyplay`, and takes its look for the game.
fn save_sidecar(app: &App, g: &ConvertGame, mut d: Doc) -> Done {
    d.stamp("", "WittyPlay", module_version(), SystemTime::now());
    let out = match d.encode_any() {
        Ok(o) => o,
        Err(e) => return Ok((400, json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    let p = find_sidecar(&g.path).unwrap_or_else(|| sidecar_path(&g.path));
    write_sidecar_file(&p, &out).map_err(|e| Fail::new(409, "PLAY409", e))?;
    // The look is the game's at once; details, pictures and the core come with the next scan.
    let _ = set_game_picture(app, g.id, PICTURE_BY_FILE, d.for_game(0, &g.console, &file_name(&g.path), &g.title));
    let verdict = if d.game.is_some() { verdict_of(app, &d, g.id, &g.path) } else { Verdict::Unknown };
    crate::sidecar::set_state(
        app,
        g.id,
        Some(&SidecarState { path: p.to_string_lossy().into_owned(), verdict: verdict.as_str().into(), ..Default::default() }),
    );
    Ok((200, json!({"saved": file_name(&p), "size": out.len(), "verdict": verdict.as_str()})))
}

/// GET /games/{id}/wittyplay/download: the game's `.wittyplay` as an archive, pictures and all, to share. A game without
/// one gets a draft gathered from beside it.
pub async fn do_download(app: &App, host: &HostClient, who: &Who, id: &str) -> Result<Response, Fail> {
    who.admin_only()?;
    let g = sidecar_game(app, host, id).await?;
    let mut d = if let Some(p) = find_sidecar(&g.path) {
        read_sidecar(&p).map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?
    } else {
        let (gathered, _) = gather(&g.path).unwrap_or_else(|_| (None, Found::default()));
        let mut d = library_doc(app, &g, gathered);
        if let Some(game) = d.game.as_mut()
            && game.identity.is_none()
        {
            game.identity = Some(identity_for(app, &g, None));
        }
        d.stamp("", "WittyPlay", module_version(), SystemTime::now());
        d
    };
    let b = match d.encode_archive() {
        Ok(b) => b,
        Err(e) => return Ok(reply(422, &json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    let name: String = game_base_name(&file_name(&g.path))
        .chars()
        .map(|c| if (c as u32) < 0x20 || matches!(c, '"' | '\\' | '/') { '_' } else { c })
        .collect();
    let disposition = format!("attachment; filename=\"{name}{EXT}\"");
    let h = [
        (header::CONTENT_TYPE, ARCHIVE_MEDIA_TYPE.to_string()),
        (header::CONTENT_DISPOSITION, disposition),
        (header::CACHE_CONTROL, "no-store".to_string()),
    ];
    Ok((StatusCode::OK, h, b).into_response())
}

/// POST /games/{id}/wittyplay/import[?force=1]: a `.wittyplay` someone shared. It is checked whole, and compared with this
/// game's file: one made for another dump answers 409 and is kept only with `force`.
pub async fn do_import(app: &App, host: &HostClient, who: &Who, id: &str, q: &[(String, String)], body: &[u8]) -> Done {
    who.admin_only()?;
    let g = sidecar_game(app, host, id).await?;
    let b = &body[..body.len().min(MAX_FILE + 1)];
    let d = match Doc::parse(b) {
        Ok(d) => d,
        Err(e) => return Ok((400, json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    if d.game.is_some() {
        let v = verdict_of(app, &d, g.id, &g.path);
        if v == Verdict::Other && first(q, "force") != Some("1") {
            return Ok((
                409,
                json!({"error": "this .wittyplay was made for another dump of this game (its size or checksum differs)", "verdict": v.as_str()}),
            ));
        }
    }
    save_sidecar(app, &g, d)
}

/// What the write-out route takes.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WriteoutBody {
    overwrite: bool,
}

/// POST /games/{id}/wittyplay/writeout {overwrite}: the game's `.wittyplay` out to the standard files.
pub async fn do_writeout(app: &App, host: &HostClient, who: &Who, id: &str, body: &[u8]) -> Done {
    who.admin_only()?;
    let g = sidecar_game(app, host, id).await?;
    let b: WriteoutBody = read_json(body, 1 << 10, "").unwrap_or_default();
    let Some(p) = find_sidecar(&g.path) else { return Err(Fail::not_found("this game has no .wittyplay to write out")) };
    let d = read_sidecar(&p).map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?;
    match write_out(&g.path, Some(&d), &g.console, &Options { overwrite: b.overwrite, ..Default::default() }) {
        Ok(out) => Ok((200, serde_json::to_value(&out).map_err(|e| Fail::failed("the answer could not be written", e))?)),
        Err(e) => Ok((409, json!({"error": e, "written": wittyplay_gamefiles::Written::default()}))),
    }
}

async fn get_one(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_get(&app, cx.host(), &Who::of(&cx)?, &id).await))
}
async fn put_one(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_put(&app, cx.host(), &Who::of(&cx)?, &id, &body).await))
}
async fn picture(
    State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    let name = first(&q, "name").unwrap_or_default();
    Ok(do_picture(&app, cx.host(), &Who::of(&cx)?, &id, name).await.unwrap_or_else(IntoResponse::into_response))
}
async fn download(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(do_download(&app, cx.host(), &Who::of(&cx)?, &id).await.unwrap_or_else(IntoResponse::into_response))
}
async fn import(
    State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Problem> {
    Ok(done(do_import(&app, cx.host(), &Who::of(&cx)?, &id, &q, &body).await))
}
async fn writeout(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_writeout(&app, cx.host(), &Who::of(&cx)?, &id, &body).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::kit::{Fixture, png};

    fn admin() -> Who {
        Who { id: 1, admin: true, ..Default::default() }
    }

    fn viewer() -> Who {
        Who { id: 3, ..Default::default() }
    }

    fn ok(d: Done) -> (u16, Value) {
        d.unwrap_or_else(|e| panic!("refused: {} {}", e.status, e.message))
    }

    fn put_body(v: Value) -> Vec<u8> {
        serde_json::to_vec(&v).unwrap()
    }

    /// The editor: a draft from beside the game, saving with a picture, the picture, sharing, and an import for another
    /// dump refused (Go TestSidecarEditorAPI).
    #[tokio::test]
    async fn the_sidecar_editor_api() {
        let f = Fixture::new().await;
        let p = f.game(7, "Made Up Quest (USA).sfc");
        assert_eq!(do_get(&f.app, &f.host, &viewer(), "7").await.unwrap_err().status, 403, "a viewer opened the editor");
        let (status, v) = ok(do_get(&f.app, &f.host, &admin(), "7").await);
        assert_eq!((status, &v["exists"], &v["draft"]), (200, &json!(false), &json!(true)), "{v}");
        assert_eq!(v["name"], "Made Up Quest (USA).wittyplay");
        assert_eq!(v["limits"]["maxPerRole"], 32);

        let png64 = format!("data:image/png;base64,{}", STANDARD.encode(png()));
        let body = put_body(json!({
            "doc": {"wittyplay": 2, "game": {"details": {"title": "Edited", "year": 1994}, "cheats": [{"label": "Lives", "code": "7E0DBE:09"}]}},
            "images": {"boxfront": png64},
        }));
        let (status, saved) = ok(do_put(&f.app, &f.host, &admin(), "7", &body).await);
        assert_eq!((status, &saved["saved"]), (200, &json!("Made Up Quest (USA).wittyplay")), "{saved}");
        let bad = put_body(json!({"doc": {"wittyplay": 2, "game": {"details": {"year": 12}, "play": {"rotation": 45}}}}));
        let (status, b) = ok(do_put(&f.app, &f.host, &admin(), "7", &bad).await);
        assert!(
            status == 400 && b.to_string().contains("game.details.year") && b.to_string().contains("game.play.rotation"),
            "every problem comes back: {status} {b}"
        );
        let r = do_picture(&f.app, &f.host, &admin(), "7", "images/boxfront.png").await.unwrap();
        assert_eq!((r.status(), r.headers()["content-type"].to_str().unwrap()), (StatusCode::OK, "image/png"));
        assert_eq!(do_picture(&f.app, &f.host, &admin(), "7", "../../etc/passwd").await.unwrap_err().status, 404, "a name outside");

        // More box art: two added after the first, then the last shown first and the first taken out.
        let more = put_body(json!({
            "doc": {"wittyplay": 2, "game": {"details": {"title": "Edited"}, "artwork": {"boxfront": "images/boxfront.png"}}},
            "add": {"boxfront": [png64, png64]},
        }));
        assert_eq!(ok(do_put(&f.app, &f.host, &admin(), "7", &more).await).0, 200, "add pictures");
        let reorder = put_body(json!({"doc": {"wittyplay": 2, "game": {"details": {"title": "Edited"},
            "artwork": {"boxfront": ["images/boxfront-3.png", "images/boxfront-2.png"]}}}}));
        assert_eq!(ok(do_put(&f.app, &f.host, &admin(), "7", &reorder).await).0, 200, "reorder");
        let d = read_sidecar(&find_sidecar(&p).unwrap()).unwrap();
        let art = &d.game.as_ref().unwrap().artwork;
        assert!(
            art.0["boxfront"].len() == 2
                && art.first("boxfront") == "images/boxfront-3.png"
                && !d.files.contains_key("images/boxfront.png"),
            "after reorder: {art:?}"
        );

        // A file from a later version: read for what's known, flagged, and saved without losing the rest.
        let later = put_body(json!({"doc": {"wittyplay": 9, "sparkle": {"x": 1}, "game": {"details": {"title": "Edited"},
            "artwork": {"boxfront": ["images/boxfront-3.png", "images/boxfront-2.png"]}}}}));
        assert_eq!(ok(do_put(&f.app, &f.host, &admin(), "7", &later).await).0, 200, "save a later version");
        let (_, nv) = ok(do_get(&f.app, &f.host, &admin(), "7").await);
        let doc = nv["doc"].to_string();
        assert!(
            nv["newer"] == true && nv["version"] == 2 && doc.contains(r#""wittyplay":9"#) && doc.contains(r#""sparkle""#),
            "a later version: {nv}"
        );

        let r = do_download(&f.app, &f.host, &admin(), "7").await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert!(r.headers()["content-disposition"].to_str().unwrap().contains("Made Up Quest (USA).wittyplay"));
        let bytes = axum::body::to_bytes(r.into_body(), 1 << 26).await.unwrap();
        let shared = Doc::parse(&bytes).unwrap();
        assert_eq!(shared.game.unwrap().details.unwrap().title, "Edited");
        let mut other = Doc::new(2);
        other.game = Some(wittyplay_file::About {
            details: Some(wittyplay_file::Details { title: "Other".into(), ..Default::default() }),
            identity: Some(wittyplay_file::Identity { size: 123_456_789, ..Default::default() }),
            ..Default::default()
        });
        let ob = other.encode_any().unwrap();
        let (status, _) = ok(do_import(&f.app, &f.host, &admin(), "7", &[], &ob).await);
        assert_eq!(status, 409, "another dump imported");
        let forced = [("force".to_string(), "1".to_string())];
        assert_eq!(ok(do_import(&f.app, &f.host, &admin(), "7", &forced, &ob).await).0, 200, "forced");
        let (status, w) = ok(do_writeout(&f.app, &f.host, &admin(), "7", b"{}").await);
        assert!(status == 200 && w.to_string().contains("gamelist.xml"), "writeout: {status} {w}");
        let leftovers: Vec<_> = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "a temporary file was left behind");
    }

    /// Only an administrator edits, and a game that isn't known or has no file says so (Go's adminRoute and sidecarGame).
    #[tokio::test]
    async fn the_editor_is_for_administrators_and_known_games() {
        let f = Fixture::new().await;
        f.game(7, "Made Up Quest (USA).sfc");
        for (name, r) in [
            ("get", do_get(&f.app, &f.host, &viewer(), "7").await.map(|_| ())),
            ("put", do_put(&f.app, &f.host, &viewer(), "7", b"{}").await.map(|_| ())),
            ("picture", do_picture(&f.app, &f.host, &viewer(), "7", "x").await.map(|_| ())),
            ("download", do_download(&f.app, &f.host, &viewer(), "7").await.map(|_| ())),
            ("import", do_import(&f.app, &f.host, &viewer(), "7", &[], b"{}").await.map(|_| ())),
            ("writeout", do_writeout(&f.app, &f.host, &viewer(), "7", b"{}").await.map(|_| ())),
        ] {
            assert_eq!(r.unwrap_err().status, 403, "{name}");
        }
        let e = do_get(&f.app, &f.host, &admin(), "500").await.unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (404, "game not found"));
        let e = do_get(&f.app, &f.host, &admin(), "8").await.unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (404, "this game's file isn't known yet: scan its library first"));
        let e = do_picture(&f.app, &f.host, &admin(), "7", "images/boxfront.png").await.unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (404, "no .wittyplay"));
        let e = do_writeout(&f.app, &f.host, &admin(), "7", b"{}").await.unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (404, "this game has no .wittyplay to write out"));
        let (status, b) = ok(do_import(&f.app, &f.host, &admin(), "7", &[], b"not a wittyplay").await);
        assert!(status == 400 && b["problems"].is_array(), "{status} {b}");
    }
}
