// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which version of a game comes first in one library: its own order of regions, or the server's (`gamingRegionOrder`)
//! while it has none. The orders are given to the archive crate, which everything that chooses among versions asks: an
//! archive's file to play, which version leads a game, and whose name and pictures are used.

use super::review::{games_library, rescan};
use crate::api::AppState;
use crate::app::App;
use crate::web::{Done, Fail, Who, body, done, path_int};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use witty::host::HostClient;
use witty::web::{Path, Response, Router, get};
use witty::{Cx, Problem};
use wittyplay_archive::{set_library_orders, set_region_order, valid_region_order};
use wittyplay_scan::store::regions_changed;

/// Each library's own order, by the library's id.
const CFG_LIBRARY_REGIONS: &str = "libraryRegions";
const SETTING: &str = "gamingRegionOrder";

type Orders = BTreeMap<i64, Vec<String>>;

/// One change of the kept orders at a time.
static CHANGING: Mutex<()> = Mutex::new(());

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/libraries/{id}/region-order", get(order_get).put(order_put))
}

fn own_orders(app: &App) -> Result<Orders, Fail> {
    Ok(app.config(CFG_LIBRARY_REGIONS)?.unwrap_or_default())
}

/// Makes the orders kept now the ones in use.
pub async fn use_orders(app: &App, host: &HostClient) {
    set_region_order(&crate::api::gaming_settings::setting_text(app, host, SETTING).await);
    if let Ok(o) = own_orders(app) {
        set_library_orders(o.iter().map(|(id, order)| (*id, order.join(","))));
    }
}

/// The server's order changed: the libraries that go by it are gone over again.
pub async fn server_order_changed(app: &App, host: &HostClient) {
    use_orders(app, host).await;
    let own = own_orders(app).unwrap_or_default();
    let Ok(all) = host.list_libraries().await else { return };
    for id in all.libraries.iter().filter(|l| l.kind == "games").filter_map(|l| l.id.parse::<i64>().ok()) {
        if !own.contains_key(&id) {
            go_over(app, host, id).await;
        }
    }
}

/// The next scan of a library chooses among versions again, and is asked for now.
async fn go_over(app: &App, host: &HostClient, library: i64) {
    if let Ok(db) = app.db()
        && let Err(e) = regions_changed(&db, library)
    {
        tracing::warn!(cat = "games", library, err = %e, "a library's versions could not be sent to be chosen again");
    }
    rescan(host, library).await;
}

/// Forgets a library the server no longer has.
pub fn forget_library(app: &App, library: i64) {
    let _one = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Ok(mut o) = own_orders(app)
        && o.remove(&library).is_some()
    {
        let _ = app.set_config(CFG_LIBRARY_REGIONS, Some(&o));
    }
}

/// GET /libraries/{id}/region-order: the library's own order (null while it goes by the server's), and the server's.
pub async fn do_get(app: &App, host: &HostClient, who: &Who, library: i64) -> Done {
    who.admin_only()?;
    let id = games_library(host, library).await?;
    let server = crate::api::gaming_settings::setting_text(app, host, SETTING).await;
    let server = crate::api::gaming_settings::split_non_empty(&server);
    Ok((200, json!({"order": own_orders(app)?.get(&id), "server": server})))
}

/// PUT /libraries/{id}/region-order {order}: gives the library an order of its own, or with null the server's again.
pub async fn do_put(app: &App, host: &HostClient, who: &Who, library: i64, raw: &[u8]) -> Done {
    #[derive(Deserialize)]
    struct Put {
        order: Value,
    }
    who.admin_only()?;
    let id = games_library(host, library).await?;
    let bad = || Fail::bad("order: a list of regions, each once, or null for the server's order");
    let b: Put = body(raw, 4 << 10).map_err(|_| bad())?;
    let order: Option<Vec<String>> = serde_json::from_value(b.order).map_err(|_| bad())?;
    if order.as_ref().is_some_and(|o| o.iter().any(|r| r.contains([',', ' '])) || !valid_region_order(&o.join(","))) {
        return Err(bad());
    }
    let changed = {
        let _one = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        let mut o = own_orders(app)?;
        let was = match &order {
            Some(order) => o.insert(id, order.clone()),
            None => o.remove(&id),
        };
        if was != order {
            app.set_config(CFG_LIBRARY_REGIONS, Some(&o))?;
        }
        was != order
    };
    if changed {
        use_orders(app, host).await;
        go_over(app, host, id).await;
    }
    do_get(app, host, who, id).await
}

async fn order_get(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("library not found")))) };
    Ok(done(do_get(&app, cx.host(), &who, id).await))
}

async fn order_put(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&cx)?;
    let Ok(id) = path_int(&id, "id") else { return Ok(done(Err(Fail::not_found("library not found")))) };
    Ok(done(do_put(&app, cx.host(), &who, id, &raw).await))
}
