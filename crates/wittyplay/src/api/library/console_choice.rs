// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which console one library's games are for. A library holds many consoles unless someone says it holds one: then a
//! file whose type several consoles share is taken as that one's.

use super::review::games_library;
use crate::api::AppState;
use crate::app::App;
use crate::web::{Done, Fail, Who, body, done, path_int};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use witty::host::HostClient;
use witty::web::{Path, Response, Router, get};
use witty::{Cx, Problem};
use wittyplay_core::consoles::{AUTO, by_id, valid_library_console};

/// Each library's console, by the library's id. A library not named here holds many.
const CFG_LIBRARY_CONSOLES: &str = "libraryConsoles";

type Chosen = BTreeMap<i64, String>;

/// One change of the kept choices at a time.
static CHANGING: Mutex<()> = Mutex::new(());

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/libraries/{id}/console", get(console_get).put(console_put))
}

fn chosen(app: &App) -> Result<Chosen, Fail> {
    Ok(app.config(CFG_LIBRARY_CONSOLES)?.unwrap_or_default())
}

/// A library's console, or [`AUTO`]: also when the console chosen is gone, as one someone added may be.
pub fn console_of(app: &App, library: i64) -> String {
    let id = chosen(app).unwrap_or_default().remove(&library);
    id.filter(|id| by_id(id).is_some()).unwrap_or_else(|| AUTO.to_string())
}

/// Forgets a library the server no longer has.
pub fn forget_library(app: &App, library: i64) {
    let _one = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Ok(mut all) = chosen(app)
        && all.remove(&library).is_some()
    {
        let _ = app.set_config(CFG_LIBRARY_CONSOLES, Some(&all));
    }
}

/// Keeps a games library's console. Says whether it changed.
fn keep(app: &App, library: i64, console: &str) -> Result<bool, Fail> {
    if !valid_library_console(console, false) {
        return Err(Fail::bad("WittyPlay doesn’t know that console. Choose one from the list."));
    }
    let _one = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = chosen(app)?;
    let was = if console == AUTO { all.remove(&library) } else { all.insert(library, console.to_string()) };
    let changed = was.as_deref().unwrap_or(AUTO) != console;
    if changed {
        app.set_config(CFG_LIBRARY_CONSOLES, Some(&all))?;
    }
    Ok(changed)
}

/// GET /libraries/{id}/console: the library's console, `auto` while each file's is worked out from the file.
pub async fn do_get(app: &App, host: &HostClient, who: &Who, library: i64) -> Done {
    who.admin_only()?;
    let id = games_library(host, library).await?;
    Ok((200, json!({"console": console_of(app, id)})))
}

/// PUT /libraries/{id}/console {console}: keeps it and starts the library's scan again. `scanning` is false when the
/// server didn't start one, and the next scan uses the choice.
pub async fn do_put(app: &App, host: &HostClient, who: &Who, library: i64, raw: &[u8]) -> Done {
    #[derive(Deserialize)]
    struct Put {
        console: String,
    }
    who.admin_only()?;
    let id = games_library(host, library).await?;
    let b: Put = body(raw, 4 << 10).map_err(|_| Fail::bad("Choose a console from the list."))?;
    let changed = keep(app, id, &b.console)?;
    let scanning = changed && host.rescan_library(&id.to_string()).await.is_ok();
    Ok((200, json!({"console": console_of(app, id), "changed": changed, "scanning": scanning})))
}

async fn console_get(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("library not found")))) };
    Ok(done(do_get(&app, cx.host(), &who, id).await))
}

async fn console_put(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("library not found")))) };
    Ok(done(do_put(&app, cx.host(), &who, id, &raw).await))
}
