// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Brand logos (Go's api/gamelogos.go): WittyPlay can put real console logos on its cartridges and
//! cases. Nothing is bundled; an administrator turns it on and confirms a warning first, and the
//! logos then come from Wikimedia Commons, once, kept in the module's own folder and served by it,
//! with their source and licence kept.

use super::serve_picture;
use crate::api::AppState;
use crate::app::App;
use crate::brand::{BRAND_LOGOS_VERSION, CFG_BRAND_LOGOS, CFG_BRAND_LOGOS_AT, brand_logo_consoles, logos_agreed};
use crate::play::game::ROUTE_BASE;
use crate::web::{Done, Fail, Who, body, done, path_int};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use witty::web::{IntoResponse, Path, Query, Response, Router, get};
use witty::{Cx, Problem};
use wittyplay_meta::logos::{BRAND_LOGO_KINDS, LOGO_CONSOLE, LOGO_PENDING, LogoError};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/games/brand-logos", get(get_logos).put(put_logos).delete(delete_logos))
        .route("/game-logos/{id}/image", get(logo_image))
}

fn logo_fail(e: LogoError) -> Fail {
    Fail::failed("the logos can't be read", e)
}

/// What an administrator confirms before any logo is downloaded. The settings page shows these
/// words; the module keeps its own copy so every client shows the same.
pub const BRAND_LOGO_WARNING: &[&str] = &[
    "Console and game studio logos are trademarks of their owners.",
    "They are downloaded from Wikimedia Commons for personal, non-commercial display on this server only: console logos by themselves, a game studio's only when you choose one.",
    "This server and WittyPlay are not endorsed by, sponsored by or affiliated with any of the owners.",
    "You are responsible for how they are used here.",
    "Each logo's source and licence is recorded and shown in the credits. You can remove every downloaded logo at any time.",
];

/// GET /games/brand-logos: whether WittyPlay shows console logos and, when it does, each console's
/// logo it has (by console id) with where it came from.
pub fn do_brand_logos(app: &App, who: &Who) -> Done {
    let db = app.db()?;
    let on = logos_agreed(&db);
    let mut out = Map::new();
    out.insert("enabled".into(), json!(on));
    out.insert("logos".into(), json!({}));
    out.insert("warning".into(), json!(BRAND_LOGO_WARNING));
    let mut pending = 0;
    if on {
        let l = app.logos()?;
        let mut list = Map::new();
        for (id, name) in brand_logo_consoles() {
            let Some(g) = l.logo_for(LOGO_CONSOLE, &name).map_err(logo_fail)? else { continue };
            if g.status == LOGO_PENDING {
                pending += 1;
            }
            if !g.has {
                continue;
            }
            let mut o = Map::new();
            o.insert("id".into(), json!(g.id));
            o.insert("version".into(), json!(g.version));
            o.insert("opaque".into(), json!(g.opaque));
            o.insert("name".into(), json!(g.name));
            o.insert("url".into(), json!(format!("{ROUTE_BASE}/game-logos/{}/image?v={}", g.id, g.version)));
            for (k, v) in [
                ("source", &g.source),
                ("sourceUrl", &g.source_url),
                ("license", &g.license),
                ("licenseUrl", &g.license_url),
                ("credit", &g.credit),
            ] {
                if !v.is_empty() {
                    o.insert(k.into(), json!(v));
                }
            }
            list.insert(id, Value::Object(o));
        }
        out.insert("logos".into(), Value::Object(list));
    }
    if who.admin {
        let at = app.config::<i64>(CFG_BRAND_LOGOS_AT)?.unwrap_or(0);
        out.insert("pending".into(), json!(pending));
        out.insert("agreedAt".into(), json!(if at > 0 { at.to_string() } else { String::new() }));
    }
    Ok((200, Value::Object(out)))
}

#[derive(Deserialize, Default)]
struct LogosPut {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    accepted: bool,
}

/// PUT /games/brand-logos {enabled, accepted}: turning them on needs `accepted`, the
/// administrator's confirmation of the warning. Turning them off stops downloads and stops showing
/// them; what was downloaded stays until removed.
pub fn do_put_brand_logos(app: &App, who: &Who, raw: &[u8]) -> Done {
    who.admin_only()?;
    let b: LogosPut = body(raw, 1 << 20)?;
    if b.enabled && !b.accepted {
        return Err(Fail::bad("Confirm the warning about trademarks first."));
    }
    let v = if b.enabled { BRAND_LOGOS_VERSION } else { "0" };
    app.set_config(CFG_BRAND_LOGOS, Some(&v.to_string()))?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    app.set_config(CFG_BRAND_LOGOS_AT, Some(&now))?;
    if b.enabled {
        let mut names: Vec<String> = brand_logo_consoles().into_values().collect();
        names.sort();
        app.logos()?.agreed(&names).map_err(logo_fail)?;
    }
    tracing::info!(cat = "games", on = b.enabled, by = who.id, "wittyplay: console logos");
    do_brand_logos(app, who)
}

/// DELETE /games/brand-logos: removes every downloaded console and game studio logo, files and
/// all, and turns them off. A logo an administrator uploaded is theirs, and stays.
pub fn do_delete_brand_logos(app: &App, who: &Who) -> Done {
    who.admin_only()?;
    app.set_config(CFG_BRAND_LOGOS, Some(&"0".to_string()))?;
    let l = app.logos()?;
    let mut n = 0;
    for kind in BRAND_LOGO_KINDS {
        n += l.forget_downloaded_kind(kind).map_err(logo_fail)?;
    }
    tracing::info!(cat = "games", removed = n, by = who.id, "wittyplay: console logos removed");
    Ok((200, json!({"removed": n, "enabled": false})))
}

/// GET /game-logos/{id}/image?variant=white|dark|original: where a logo the module downloaded is,
/// while brand logos are on; 404 otherwise.
pub fn do_logo_image(app: &App, id: i64, variant: &str) -> Result<std::path::PathBuf, Fail> {
    let none = || Fail::not_found("no such logo");
    let db = app.db()?;
    if !logos_agreed(&db) {
        return Err(none());
    }
    let l = app.logos()?;
    let g = l.logo_by_id(id).map_err(|_| none())?;
    l.image_path(&g, variant).ok_or_else(none)
}

async fn get_logos(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_brand_logos(&app, &who)))
}

async fn put_logos(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_put_brand_logos(&app, &who, &raw)))
}

async fn delete_logos(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_delete_brand_logos(&app, &who)))
}

async fn logo_image(
    witty::web::State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response, Problem> {
    Who::of(&app, &cx)?;
    let r = path_int(&id, "id")
        .map_err(|_| Fail::not_found("no such logo"))
        .and_then(|id| do_logo_image(&app, id, crate::web::first(&q, "variant").unwrap_or("")));
    Ok(match r {
        Ok(p) => serve_picture(&p, "private, max-age=604800"),
        Err(f) => f.into_response(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (tempfile::TempDir, App) {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(Some(d.path().to_path_buf()));
        (d, a)
    }

    /// Logos are off until an administrator confirms the warning, and only an administrator may
    /// turn them on or remove them (Go TestConsolePhotosAndBrandLogos, the logo half).
    #[test]
    fn brand_logos_need_consent() {
        let (_d, app) = app();
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let plain = Who { id: 2, ..Default::default() };
        let (_, v) = do_brand_logos(&app, &plain).unwrap();
        assert_eq!(v["enabled"], false);
        assert_eq!(v["warning"].as_array().unwrap().len(), 5);
        assert!(v.get("agreedAt").is_none(), "only an administrator sees when");
        assert_eq!(do_put_brand_logos(&app, &plain, br#"{"enabled":true,"accepted":true}"#).unwrap_err().status, 403);
        let e = do_put_brand_logos(&app, &admin, br#"{"enabled":true}"#).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (400, "Confirm the warning about trademarks first."));
        let (_, v) = do_put_brand_logos(&app, &admin, br#"{"enabled":true,"accepted":true}"#).unwrap();
        assert_eq!(v["enabled"], true);
        assert!(!v["agreedAt"].as_str().unwrap().is_empty());
        let (_, v) = do_delete_brand_logos(&app, &admin).unwrap();
        assert_eq!((v["removed"].clone(), v["enabled"].clone()), (json!(0), json!(false)));
        assert_eq!(do_brand_logos(&app, &plain).unwrap().1["enabled"], false);
        assert_eq!(do_logo_image(&app, 1, "").unwrap_err().status, 404);
    }
}
