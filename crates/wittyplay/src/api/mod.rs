// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's routes, as `api.json` names them. Each group of routes is a file of its own with a
//! `routes()` that this file merges, so groups can be ported side by side.

mod achievements;
mod background;
mod bezels;
mod cheats;
mod consoles;
mod controls;
mod cores;
mod custom;
pub mod docker;
pub mod emulators;
pub mod games;
mod gaming;
mod gaming_settings;
mod home;
mod invites;
pub mod library;
pub mod online;
mod options;
mod patches;
mod performance;
pub mod play;
mod profiles;
mod saves;
mod seats;
mod setup;
mod shots;

use crate::app::App;
use std::sync::Arc;
use witty::web::{IntoResponse, Response, Router, StatusCode};

pub use cores::UnpackedCache;

/// What a route of this module is given.
pub type AppState = witty::web::State<Arc<App>>;

/// Answers a path no route has. Tests tell it from a route's own 404 by its header.
async fn no_route() -> Response {
    (StatusCode::NOT_FOUND, [("x-wittyplay-no-route", "1")], "no such route").into_response()
}

/// Every route, over the module's state.
pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .merge(consoles::routes())
        .merge(cores::routes())
        .merge(custom::routes())
        .merge(performance::routes())
        .merge(gaming::routes())
        .merge(gaming_settings::routes())
        .merge(play::routes())
        .merge(shots::routes())
        .merge(games::routes())
        .merge(saves::routes())
        .merge(seats::routes())
        .merge(online::routes())
        .merge(invites::routes())
        .merge(docker::routes())
        .merge(emulators::routes())
        .merge(profiles::routes())
        .merge(controls::routes())
        .merge(background::routes())
        .merge(achievements::routes())
        .merge(home::routes())
        .merge(bezels::routes())
        .merge(cheats::routes())
        .merge(options::routes())
        .merge(patches::routes())
        .merge(setup::routes())
        .fallback(no_route)
        .with_state(app)
    Router::new().merge(gaming::routes()).merge(library::routes()).fallback(no_route).with_state(app)
}

/// The operations served as sockets (`x-witty-socket`), registered with `Module::socket` in
/// `main.rs` rather than in [`router`].
pub const SOCKETS: &[&str] = &["openPlayStreamSocket", "kasmSocket"];

/// The `api.json` operations that have no route yet: (method, path, operationId). Each port of a
/// route group takes its lines out; the test `every_operation_has_a_route` keeps this list exact,
/// and it is empty when the port is done.
#[cfg(test)]
pub const PENDING: &[(&str, &str, &str)] = &[
    ("GET", "/convert/counts", "getSetupConvertCounts"),
    ("POST", "/convert", "startSetupConvert"),
    ("GET", "/games/wittyplay/convert", "getConvertCounts"),
    ("POST", "/games/wittyplay/convert", "startConvert"),
    ("DELETE", "/games/wittyplay/convert", "stopConvert"),
    ("GET", "/games/wittyplay/convert/status", "getConvertStatus"),
    ("GET", "/games/{id}/wittyplay", "getGameSidecar"),
    ("PUT", "/games/{id}/wittyplay", "putGameSidecar"),
    ("GET", "/games/{id}/wittyplay/picture", "getGameSidecarPicture"),
    ("GET", "/games/{id}/wittyplay/download", "downloadGameSidecar"),
    ("POST", "/games/{id}/wittyplay/import", "importGameSidecar"),
    ("POST", "/games/{id}/wittyplay/writeout", "writeoutGameSidecar"),
];

#[cfg(test)]
mod pages_tests;
#[cfg(test)]
mod tests;
