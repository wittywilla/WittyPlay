// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's page as an administrator changes it: its details, typed by hand (`PUT /items/{id}`),
//! and its cover and backdrop (`GET /items/{id}/artwork` lists what there is to choose from, and the
//! same `PUT` takes the choice). What someone chose here is marked as theirs, and sources leave it.
//!
//! A view may only load pictures through the module, so every choice is an address of
//! `GET /items/{id}/artwork/file?ref=`: `current:poster`, `beside:<file name>`, or the source's own
//! address of the picture.

use super::{image_type, serve_bytes};
use crate::api::AppState;
use crate::app::App;
use crate::beside::{Shelf, body_of};
use crate::details::list_of;
use crate::gameitem::{Game, route_game, visible_item};
use crate::web::{Done, Fail, Who, body, done, first};
use crate::worker::PictureError;
use bytes::Bytes;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use witty::host::{HostClient, Item, ItemPatch};
use witty::web::{HeaderMap, IntoResponse, Path, Query, Response, Router, get, put};
use witty::{Cx, Problem};
use wittyplay_file::MAX_IMAGE;

/// The biggest picture taken from the server or from beside a game.
const MOST_PICTURE: usize = 12 << 20;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/items/{id}", put(put_item))
        .route("/items/{id}/artwork", get(artwork))
        .route("/items/{id}/artwork/file", get(artwork_file))
}

/// The two pictures a game has, and the role of a file beside it that gives each.
const KINDS: [(&str, &str); 2] = [("poster", "boxfront"), ("backdrop", "fanart")];

fn role_of(kind: &str) -> Result<&'static str, Fail> {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, r)| *r).ok_or_else(|| Fail::bad("kind is poster or backdrop"))
}

/// Text as a value of a query.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// [`encode`] undone.
fn decode(s: &str) -> Option<String> {
    let (mut out, mut at) = (Vec::with_capacity(s.len()), s.bytes());
    while let Some(b) = at.next() {
        if b == b'%' {
            let hex = [at.next()?, at.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

pub(crate) fn address(id: i64, reference: &str) -> String {
    format!("/items/{id}/artwork/file?ref={}", encode(reference))
}

fn picture_of<'a>(it: &'a Item, kind: &str) -> Option<&'a str> {
    let p = it.pictures.as_ref()?;
    let id = if kind == "poster" { p.poster.as_deref() } else { p.backdrop.as_deref() };
    id.filter(|i| !i.is_empty())
}

async fn game_item(host: &HostClient, id: i64) -> Result<(Item, Game), Fail> {
    let it = visible_item(host, id).await?;
    let g = Game::of(&it).ok_or_else(|| Fail::not_found("not found"))?;
    Ok((it, g))
}

/// GET /items/{id}/artwork?kind=poster|backdrop: what there is to choose from: the picture in use,
/// those beside the game, and those of the sources that are on. `warning` names a source that
/// couldn't answer.
pub async fn do_artwork(app: &App, host: &HostClient, who: &Who, id: i64, kind: &str) -> Done {
    who.admin_only()?;
    let role = role_of(kind)?;
    let (it, g) = game_item(host, id).await?;
    let mut refs: Vec<(String, String)> = Vec::new();
    if picture_of(&it, kind).is_some() {
        refs.push(("current".into(), format!("current:{kind}")));
    }
    if let Some(shelf) = Shelf::of(app, &it) {
        let beside = shelf.beside();
        refs.extend(beside.pictures.iter().filter(|(r, _)| r == role).map(|(_, n)| ("local".into(), format!("beside:{n}"))));
    }
    let mut warning = String::new();
    if let Some(w) = app.worker() {
        let (g2, backdrop) = (g.clone(), kind == "backdrop");
        let (offers, failed) =
            tokio::task::spawn_blocking(move || w.art_offers(&g2, backdrop)).await.map_err(|e| Fail::failed("the search stopped", e))??;
        refs.extend(offers);
        if !failed.is_empty() {
            warning = format!("{} couldn't answer just now.", failed.join(" and "));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let candidates: Vec<Value> =
        refs.into_iter().filter(|(_, r)| seen.insert(r.clone())).map(|(s, r)| json!({"url": address(g.id, &r), "source": s})).collect();
    Ok((200, json!({"candidates": candidates, "warning": warning})))
}

/// The bytes of a picture by its reference.
async fn picture(app: &App, host: &HostClient, it: &Item, reference: &str) -> Result<Vec<u8>, Fail> {
    let none = || Fail::not_found("no such picture");
    let b = if let Some(kind) = reference.strip_prefix("current:") {
        let id = picture_of(it, kind).ok_or_else(none)?;
        let r = host.get_picture(id, HeaderMap::new()).await.map_err(|p| Fail::host(&p, 502, "PLAY502", "the picture can't be had"))?;
        body_of(r, MOST_PICTURE).await.map_err(|e| Fail::failed("the picture can't be read", e))?.ok_or_else(none)?
    } else if let Some(name) = reference.strip_prefix("beside:") {
        let shelf = Shelf::of(app, it).ok_or_else(none)?;
        if !shelf.beside().pictures.iter().any(|(_, n)| n == name) {
            return Err(none());
        }
        shelf.read(host, name, MAX_IMAGE).await.map_err(|e| Fail::failed("the picture can't be read", e))?.ok_or_else(none)?
    } else {
        let w = app.worker().ok_or_else(none)?;
        let r = reference.to_string();
        let got = tokio::task::spawn_blocking(move || w.fetch_picture(&r)).await.map_err(|e| Fail::failed("it stopped", e))?;
        match got {
            Ok(file) => std::fs::read(file).map_err(|e| Fail::failed("the picture can't be read", e))?,
            Err(PictureError::None) => return Err(none()),
            Err(PictureError::Later(why)) => return Err(Fail::new(502, "PLAY502", why)),
        }
    };
    if image_type(&b).is_none() {
        return Err(none());
    }
    Ok(b)
}

/// GET /items/{id}/artwork/file?ref=: one of the pictures to choose from.
pub async fn do_artwork_file(app: &App, host: &HostClient, who: &Who, id: i64, reference: &str) -> Result<Vec<u8>, Fail> {
    who.admin_only()?;
    let (it, _) = game_item(host, id).await?;
    picture(app, host, &it, reference).await
}

/// The reference a chosen picture's address holds: an address of the list, or a web address.
fn chosen(id: i64, value: &str) -> Result<String, Fail> {
    if let Some(r) = value.strip_prefix(&format!("/items/{id}/artwork/file?ref=")) {
        return decode(r).ok_or_else(|| Fail::bad("that picture's address can't be read"));
    }
    if value.starts_with("https://") || value.starts_with("http://") {
        return Ok(value.to_string());
    }
    Err(Fail::bad("choose a picture of the list, or give a web address"))
}

fn text(v: &Value, name: &str, most: usize) -> Result<String, Fail> {
    let s = v.as_str().ok_or_else(|| Fail::bad(format!("{name} is text")))?.trim();
    if s.len() > most {
        return Err(Fail::bad(format!("{name} is too long")));
    }
    Ok(s.to_string())
}

/// PUT /items/{id} {title?, year?, overview?, genres?, contentRating?, poster?, backdrop?}: an
/// administrator's own details and pictures for a game. A `year` of null takes it away. Answers the
/// game as it is now.
pub async fn do_put_item(app: &App, host: &HostClient, module: &HostClient, who: &Who, id: i64, raw: &[u8]) -> Done {
    who.admin_only()?;
    let b: BTreeMap<String, Value> = body(raw, 64 << 10)?;
    let (it, g) = game_item(host, id).await?;
    let mut patch = ItemPatch::default();
    let mut theirs: Vec<&str> = Vec::new();
    let mut pictures: Vec<(&str, String, Vec<u8>)> = Vec::new();
    for (name, v) in &b {
        match name.as_str() {
            "title" => {
                let t = text(v, "the title", 500)?;
                if t.is_empty() {
                    return Err(Fail::bad("a game needs a title"));
                }
                patch.title = Some(t);
                theirs.push("title");
            }
            "year" => {
                // The server has no way to take a year off, so none is 0, which is shown as none.
                patch.year = Some(match v {
                    Value::Null => 0,
                    _ => v.as_i64().filter(|y| (1..=9999).contains(y)).ok_or_else(|| Fail::bad("the year is a number"))?,
                });
                theirs.push("year");
            }
            "overview" => {
                patch.fields.insert("wittyplay.overview".into(), json!(text(v, "the overview", 20_000)?));
                theirs.push("overview");
            }
            "contentRating" => {
                patch.fields.insert("wittyplay.contentRating".into(), json!(text(v, "the content rating", 40)?));
                theirs.push("contentRating");
            }
            "genres" => {
                let all = v.as_array().filter(|a| a.len() <= 40).ok_or_else(|| Fail::bad("genres are a list"))?;
                let genres = all.iter().map(|g| text(g, "a genre", 100)).collect::<Result<Vec<_>, _>>()?;
                patch.fields.insert("wittyplay.genres".into(), json!(genres));
                theirs.push("genres");
            }
            "poster" | "backdrop" => {
                let kind = if name == "poster" { "poster" } else { "backdrop" };
                let reference = chosen(g.id, &text(v, "a picture", 4096)?)?;
                if reference == format!("current:{kind}") {
                    continue;
                }
                let bytes = picture(app, host, &it, &reference).await?;
                pictures.push((kind, reference, bytes));
            }
            _ => return Err(Fail::bad(format!("{name} can't be changed here"))),
        }
    }
    // Everything has been read, so a choice that can't be had changes nothing.
    let refused = |p: Problem| Fail::host(&p, 502, "PLAY502", "the server didn't take the change");
    let number = g.id.to_string();
    if patch != ItemPatch::default() {
        module.update_item(&number, &patch).await.map_err(refused)?;
    }
    for (kind, _, bytes) in &pictures {
        let ct = image_type(bytes).unwrap_or("image/jpeg");
        module.put_item_picture(&number, kind, ct, bytes.clone()).await.map_err(refused)?;
        theirs.push(kind);
    }
    if !theirs.is_empty() {
        app.ensure_row(&g)?;
        if let Some(mut r) = app.game_row(g.id)? {
            for f in &theirs {
                r.applied.remove(*f);
                r.edited.insert((*f).to_string());
            }
            app.exec(
                "UPDATE wittyplay_game_details SET edited = ?, applied = ? WHERE item_id = ?",
                &[&list_of(&r.edited), &list_of(&r.applied), &g.id],
            )?;
        }
        for (kind, reference, _) in &pictures {
            let sql = if *kind == "poster" {
                "UPDATE wittyplay_game_details SET poster_ref = ?, poster_url = 'item:poster' WHERE item_id = ?"
            } else {
                "UPDATE wittyplay_game_details SET backdrop_ref = ?, backdrop_url = 'item:backdrop' WHERE item_id = ?"
            };
            app.exec(sql, &[reference, &g.id])?;
        }
    }
    crate::api::listing::do_get(app, host, who, &number).await
}

macro_rules! game_id {
    ($id:expr) => {
        match route_game(&$id) {
            Ok(n) => n,
            Err(f) => return Ok(done(Err(f))),
        }
    };
}

async fn put_item(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(done(do_put_item(&app, cx.host(), cx.host_as_module(), &who, id, &raw).await))
}

async fn artwork(
    witty::web::State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(done(do_artwork(&app, cx.host(), &who, id, first(&q, "kind").unwrap_or("poster")).await))
}

async fn artwork_file(
    witty::web::State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let id = game_id!(id);
    Ok(match do_artwork_file(&app, cx.host(), &who, id, first(&q, "ref").unwrap_or("")).await {
        Ok(b) => serve_bytes(b, "private, max-age=3600"),
        Err(f) => f.into_response(),
    })
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
