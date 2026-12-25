// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's own `.wittyplay`, for the editor and for sharing . Only an administrator may use these: saving
//! writes in the owner's games folder.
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
use crate::beside::Shelf;
use crate::common::read_json;
use crate::gameitem::{game_number, visible_item};
use crate::sidecar::{ConvertGame, SidecarState, identity_for, library_doc, module_version, problems_of, state_of, verdict_of};
use crate::web::{Done, Fail, Who, done, first, reply};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;
use witty::host::HostClient;
use witty::web::{IntoResponse, Path, Query, Response, Router, State, StatusCode, get, header, post};
use witty::{Cx, Problem};
use wittyplay_file::{
    ARCHIVE_MEDIA_TYPE, ARTWORK_ROLES, DEVICES, Doc, EXT, HOTKEY_ACTIONS, MAX_FILE, MAX_IMAGE, MAX_PICTURES_PER_ROLE,
    Problem as FileProblem, TARGETS, VERSION, Verdict,
};
use wittyplay_gamefiles::{Found, GAMELIST, Options, gather, update_gamelist, write_out};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/{id}/wittyplay", get(get_one).put(put_one))
        .route("/games/{id}/wittyplay/picture", get(picture))
        .route("/games/{id}/own-art/{role}", get(own_art))
        .route("/games/{id}/wittyplay/download", get(download))
        .route("/games/{id}/wittyplay/import", post(import))
        .route("/games/{id}/wittyplay/writeout", post(writeout))
}

/// The game a route names, with what is beside it.
pub async fn sidecar_game(app: &App, host: &HostClient, id: &str) -> Result<(ConvertGame, Shelf), Fail> {
    let n = game_number(id).ok_or_else(|| Fail::not_found("game not found"))?;
    let it = visible_item(host, n).await.map_err(|_| Fail::not_found("game not found"))?;
    let shelf = Shelf::of(app, &it);
    let row = app.game_row(n)?.filter(|r| !r.path.is_empty());
    let (Some(r), Some(shelf)) = (row, shelf) else {
        return Err(Fail::not_found("this game's file isn't known yet: scan its library first"));
    };
    Ok((ConvertGame { id: n, console: r.console, title: r.title }, shelf))
}

/// What the standard files beside a game say, with their pictures.
pub async fn gathered(host: &HostClient, shelf: &Shelf) -> Result<(Option<Doc>, Found), wittyplay_file::Error> {
    let files = shelf.standard(host, true).await;
    gather(&shelf.base, &shelf.beside(), shelf.entry.as_deref(), &files)
}

/// The game's `.wittyplay`, or a draft of one.
async fn read_or_draft(app: &App, host: &HostClient, g: &ConvertGame, shelf: &Shelf) -> Result<Doc, wittyplay_file::Error> {
    match shelf.sidecar(host).await {
        Some(d) => d,
        None => Ok(library_doc(app, g, gathered(host, shelf).await.unwrap_or_default().0)),
    }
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

/// GET /games/{id}/wittyplay: the game's `.wittyplay`, or a draft gathered from beside the game, as the editor shows it.
pub async fn do_get(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    let (g, shelf) = sidecar_game(app, host, id).await?;
    let mut v = View {
        exists: false,
        name: shelf.sidecar_name(),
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
    let d = match shelf.sidecar(host).await {
        Some(read) => {
            v.exists = true;
            match read {
                Ok(d) => d,
                Err(e) => return Ok((422, json!({"error": e.to_string(), "problems": problems_of(&e), "view": v}))),
            }
        }
        None => {
            let (doc, found) = gathered(host, &shelf).await.unwrap_or_default();
            (v.draft, v.found) = (true, Some(found));
            library_doc(app, &g, doc)
        }
    };
    v.newer = d.newer();
    if d.game.is_some() {
        v.verdict = verdict_of(app, host, &d, &shelf).await.as_str().into();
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
    let (_, shelf) = sidecar_game(app, host, id).await?;
    let Some(read) = shelf.sidecar(host).await else { return Err(Fail::not_found("no .wittyplay")) };
    let d = read.map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?;
    let b = d.files.get(name).filter(|b| image_type(b).is_some()).ok_or_else(|| Fail::not_found("no such picture"))?;
    let h = [
        (header::CONTENT_TYPE, image_type(b).unwrap_or("application/octet-stream")),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    Ok((StatusCode::OK, h, b.clone()).into_response())
}

/// GET /games/{id}/own-art/{role}: the person's own picture of the game for one role (its disc or
/// cartridge is `media`), for anyone who may see the game. 404 where there is none, and the
/// asker draws its own.
async fn own_art(State(app): AppState, cx: Cx, Path((id, role)): Path<(String, String)>) -> Result<Response, Problem> {
    Ok(do_own_art(&app, cx.host(), &Who::of(&app, &cx)?, &id, &role).await.unwrap_or_else(IntoResponse::into_response))
}

pub async fn do_own_art(app: &App, host: &HostClient, _who: &Who, id: &str, role: &str) -> Result<Response, Fail> {
    let none = || Fail::not_found("no such picture");
    if !ARTWORK_ROLES.contains(&role) {
        return Err(none());
    }
    let (_, shelf) = sidecar_game(app, host, id).await?;
    let d = shelf.sidecar(host).await.and_then(Result::ok).ok_or_else(none)?;
    let b = d.game.as_ref().and_then(|g| d.files.get(g.artwork.first(role))).filter(|b| image_type(b).is_some()).ok_or_else(none)?;
    let h = [
        (header::CONTENT_TYPE, image_type(b).unwrap_or("application/octet-stream")),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, max-age=300"),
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
    let (g, shelf) = sidecar_game(app, host, id).await?;
    let b: PutBody = read_json(body, MAX_FILE * 4 / 3 + (1 << 20), "this can't be read: is it too large?")?;
    let raw = serde_json::to_vec(&b.doc).map_err(|e| Fail::bad(e.to_string()))?;
    let mut d = match Doc::parse_manifest(&raw) {
        Ok(d) => d,
        Err(e) => return Ok((400, json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    // A draft's pictures came from beside the game (or WittyPlay's own): gather them again.
    d.files = read_or_draft(app, host, &g, &shelf).await.map(|old| old.files).unwrap_or_default();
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
    save_sidecar(app, host, &g, shelf, d).await
}

/// Writes a document as the game's `.wittyplay`, and takes its look for the game.
async fn save_sidecar(app: &App, host: &HostClient, g: &ConvertGame, mut shelf: Shelf, mut d: Doc) -> Done {
    d.stamp("", "WittyPlay", module_version(), SystemTime::now());
    let out = match d.encode_any() {
        Ok(o) => o,
        Err(e) => return Ok((400, json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    let (name, size) = (shelf.sidecar_name(), out.len());
    shelf.write(app, host, &name, out).await.map_err(|e| Fail::new(409, "PLAY409", e))?;
    // The look is the game's at once; details, pictures and the core come with the next scan.
    let _ = set_game_picture(app, g.id, PICTURE_BY_FILE, d.for_game(0, &g.console, &shelf.file, &g.title));
    let verdict = if d.game.is_some() { verdict_of(app, host, &d, &shelf).await } else { Verdict::Unknown };
    let state = SidecarState { path: name.clone(), verdict: verdict.as_str().into(), ..Default::default() };
    crate::sidecar::set_state(app, g.id, Some(&state), d.controls.as_ref().filter(|_| verdict != Verdict::Other));
    Ok((200, json!({"saved": name, "size": size, "verdict": verdict.as_str()})))
}

/// GET /games/{id}/wittyplay/download: the game's `.wittyplay` as an archive, pictures and all, to share. A game without
/// one gets a draft gathered from beside it.
pub async fn do_download(app: &App, host: &HostClient, who: &Who, id: &str) -> Result<Response, Fail> {
    who.admin_only()?;
    let (g, shelf) = sidecar_game(app, host, id).await?;
    let has = shelf.beside().wittyplay.is_some();
    let mut d = read_or_draft(app, host, &g, &shelf).await.map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?;
    if !has {
        if let Some(game) = d.game.as_mut().filter(|game| game.identity.is_none()) {
            game.identity = Some(identity_for(app, host, &shelf, None).await);
        }
        d.stamp("", "WittyPlay", module_version(), SystemTime::now());
    }
    let b = match d.encode_archive() {
        Ok(b) => b,
        Err(e) => return Ok(reply(422, &json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    let name: String = shelf.base.chars().map(|c| if (c as u32) < 0x20 || matches!(c, '"' | '\\' | '/') { '_' } else { c }).collect();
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
    let (g, shelf) = sidecar_game(app, host, id).await?;
    let b = &body[..body.len().min(MAX_FILE + 1)];
    let d = match Doc::parse(b) {
        Ok(d) => d,
        Err(e) => return Ok((400, json!({"error": e.to_string(), "problems": problems_of(&e)}))),
    };
    if d.game.is_some() {
        let v = verdict_of(app, host, &d, &shelf).await;
        if v == Verdict::Other && first(q, "force") != Some("1") {
            return Ok((
                409,
                json!({"error": "this .wittyplay was made for another dump of this game (its size or checksum differs)", "verdict": v.as_str()}),
            ));
        }
    }
    save_sidecar(app, host, &g, shelf, d).await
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
    let (g, shelf) = sidecar_game(app, host, id).await?;
    let b: WriteoutBody = read_json(body, 1 << 10, "").unwrap_or_default();
    let Some(read) = shelf.sidecar(host).await else { return Err(Fail::not_found("this game has no .wittyplay to write out")) };
    let d = read.map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?;
    let mut shelf = shelf;
    match write_out_beside(app, host, &mut shelf, &d, &g.console, b.overwrite).await {
        Ok(out) => Ok((200, json!(out))),
        Err(e) => Ok((409, json!({"error": e, "written": Written::default()}))),
    }
}

/// What writing a game's `.wittyplay` out did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Written {
    /// The files written.
    pub files: Vec<String>,
    /// Files left as they were, as they were there already.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
    /// What couldn't be written.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem: String,
}

/// Writes a `.wittyplay` out to the standard files beside its game. `overwrite` replaces files WittyPlay wrote
/// earlier; a person's own always stay.
pub async fn write_out_beside(
    app: &App,
    host: &HostClient,
    shelf: &mut Shelf,
    d: &Doc,
    console: &str,
    overwrite: bool,
) -> Result<Written, String> {
    // The lines a remap or input file has already are kept.
    let old = shelf.standard(host, false).await;
    let parts = write_out(&shelf.base, d, console, &Options::default(), |n| old.get(n).cloned())?;
    let mut out = Written::default();
    let mut problems = Vec::new();
    let mut pictures = BTreeMap::new();
    for p in parts {
        if !p.role.is_empty() {
            pictures.insert(p.role.clone(), p.name.clone());
        }
        if shelf.has(&p.name) && !p.merged && !overwrite {
            out.kept.push(p.name);
            continue;
        }
        match shelf.write(app, host, &p.name, p.data).await {
            Ok(()) => out.files.push(p.name),
            Err(e) => problems.push(e),
        }
    }
    if d.game.is_some() {
        let file = shelf.file.clone();
        match shelf.update_gamelist(app, host, |old| update_gamelist(old, &file, d, &pictures)).await {
            Ok(()) => out.files.push(GAMELIST.into()),
            Err(e) => problems.push(e),
        }
    }
    if out.files.is_empty() && !problems.is_empty() {
        return Err(problems.join(". "));
    }
    out.problem = problems.join(". ");
    Ok(out)
}

async fn get_one(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_get(&app, cx.host(), &Who::of(&app, &cx)?, &id).await))
}
async fn put_one(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_put(&app, cx.host(), &Who::of(&app, &cx)?, &id, &body).await))
}
async fn picture(
    State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    let name = first(&q, "name").unwrap_or_default();
    Ok(do_picture(&app, cx.host(), &Who::of(&app, &cx)?, &id, name).await.unwrap_or_else(IntoResponse::into_response))
}
async fn download(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(do_download(&app, cx.host(), &Who::of(&app, &cx)?, &id).await.unwrap_or_else(IntoResponse::into_response))
}
async fn import(
    State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Problem> {
    Ok(done(do_import(&app, cx.host(), &Who::of(&app, &cx)?, &id, &q, &body).await))
}
async fn writeout(State(app): AppState, cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_writeout(&app, cx.host(), &Who::of(&app, &cx)?, &id, &body).await))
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
    /// dump refused.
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
        let d = f.shelf(7).sidecar(&f.host).await.unwrap().unwrap();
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
        let xml = std::fs::read_to_string(p.with_file_name("gamelist.xml")).unwrap();
        assert!(xml.contains("Made Up Quest (USA).sfc"), "{xml}");
        // A file someone else put there is theirs: nothing takes its place, and the answer says so.
        std::fs::write(p.with_extension("nfo"), "<game><title>Mine</title></game>").unwrap();
        f.fake.ours.lock().unwrap().remove(&("7".to_string(), "Made Up Quest (USA).nfo".to_string()));
        let (status, w) = ok(do_writeout(&f.app, &f.host, &admin(), "7", br#"{"overwrite":true}"#).await);
        assert!(status == 200 && w["problem"].as_str().unwrap().contains("isn't WittyPlay's"), "{w}");
        assert!(std::fs::read_to_string(p.with_extension("nfo")).unwrap().contains("Mine"), "a person's own file was replaced");
    }

    /// Only an administrator edits, and a game that isn't known or has no file says so.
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
