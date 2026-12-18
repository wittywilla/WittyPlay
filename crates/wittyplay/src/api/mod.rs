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
}

/// The operations served as sockets (`x-witty-socket`), registered with `Module::socket` in
/// `main.rs` rather than in [`router`].
pub const SOCKETS: &[&str] = &["openPlayStreamSocket", "kasmSocket"];

/// The `api.json` operations that have no route yet: (method, path, operationId). Each port of a
/// route group takes its lines out; the test `every_operation_has_a_route` keeps this list exact,
/// and it is empty when the port is done.
#[cfg(test)]
pub const PENDING: &[(&str, &str, &str)] = &[
    ("GET", "/games/recent", "listRecentGames"),
    ("GET", "/games/{id}/meta", "getGameMeta"),
    ("PUT", "/games/{id}/meta", "putGameMeta"),
    ("GET", "/libraries/{id}/games/review", "reviewGamesLibrary"),
    ("POST", "/libraries/{id}/games/review/apply", "applyGamesReview"),
    ("GET", "/libraries/{id}/games/import", "getGamesImport"),
    ("GET", "/games/{id}/versions", "listGameVersions"),
    ("PUT", "/games/{id}/version", "pickGameVersion"),
    ("POST", "/games/{id}/split", "splitGame"),
    ("PUT", "/games/{id}/console", "putGameConsole"),
    ("POST", "/games/{id}/not-a-game", "markNotAGame"),
    ("GET", "/games/facets", "listGameFacets"),
    ("GET", "/games/{id}/metadata", "getGameMetadata"),
    ("GET", "/games/{id}/art/{n}", "getGameArt"),
    ("GET", "/games/{id}/metadata/search", "searchGameMetadata"),
    ("PUT", "/games/{id}/metadata/match", "matchGameMetadata"),
    ("DELETE", "/games/{id}/metadata/match", "unmatchGameMetadata"),
    ("POST", "/games/{id}/metadata/refresh", "refreshGameMetadata"),
    ("GET", "/gamemeta/status", "getGameMetaStatus"),
    ("POST", "/gamemeta/refetch", "refetchGameMeta"),
    ("GET", "/gamemeta/sources", "getGameMetaSources"),
    ("PUT", "/gamemeta/sources", "putGameMetaSources"),
    ("POST", "/gamemeta/sources/{id}/test", "testGameMetaSource"),
    ("GET", "/games/pictures", "getGamePictures"),
    ("PUT", "/games/pictures", "putGamePictures"),
    ("GET", "/games/pictures/file", "downloadGamePictures"),
    ("POST", "/games/pictures/check", "checkGamePictures"),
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
    ("PUT", "/games/{id}/picture", "putGamePicture"),
    ("GET", "/games/brand-logos", "getBrandLogos"),
    ("PUT", "/games/brand-logos", "putBrandLogos"),
    ("DELETE", "/games/brand-logos", "deleteBrandLogos"),
    ("GET", "/game-logos/{id}/image", "getBrandLogoImage"),
    ("GET", "/games/console-photos", "getConsolePhotos"),
    ("PUT", "/games/console-photos", "putConsolePhotos"),
    ("GET", "/libraries/{id}/details/refresh", "getLibraryRefresh"),
    ("POST", "/libraries/{id}/details/refresh", "refreshLibraryDetails"),
    ("GET", "/console-photos/{id}", "getConsolePhoto"),
    ("GET", "/console-photos/{id}/image", "getConsolePhotoImage"),
    ("PUT", "/console-photos/{id}/variant", "putConsolePhotoVariant"),
];

#[cfg(test)]
mod pages_tests;
#[cfg(test)]
mod tests;
