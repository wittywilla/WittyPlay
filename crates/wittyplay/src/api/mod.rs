// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's routes, as `api.json` names them. Each group of routes is a file of its own with a
//! `routes()` that this file merges.

pub mod achievements;
pub mod background;
pub mod bezels;
mod cheats;
pub mod commands;
pub mod console_art;
mod consoles;
mod controls;
pub mod convert;
pub mod cores;
pub(crate) mod custom;
pub mod docker;
pub mod emulators;
pub mod gamefile;
pub mod games;
pub mod gaming;
mod gaming_settings;
mod home;
mod invites;
mod keep;
pub mod library;
pub mod listing;
mod manage;
pub mod online;
pub mod options;
pub mod patches;
mod pcgames;
pub mod performance;
pub mod play;
pub mod profiles;
pub mod saves;
mod seats;
pub(crate) mod server_pages;
mod setup;
pub mod shots;
pub(crate) mod sidecar;
pub mod starter;

use crate::app::App;
use crate::sources::games_off;
use crate::web::Fail;
use std::sync::Arc;
use witty::Cx;
use witty::web::{IntoResponse, Response, Router, StatusCode};

/// What a route of this module is given.
pub type AppState = witty::web::State<Arc<App>>;

/// Answers a path no route has. Tests tell it from a route's own 404 by its header.
async fn no_route() -> Response {
    (StatusCode::NOT_FOUND, [("x-wittyplay-no-route", "1")], "no such route").into_response()
}

/// What someone whose profile has games turned off is told, or `None` when they may go on.
pub fn refused(limits: &[String]) -> Option<Fail> {
    games_off(limits).then(|| Fail::new(403, "PLAY403", "Games are turned off for this profile."))
}

/// Whether a route is for people who may play. The others are an administrator's (they set games up for everyone, whatever
/// their own profile may do), the list of libraries and how a scan is going, and stopping a game: one that was running when games were turned off
/// can always be ended.
fn for_players(method: &str, path: &str) -> bool {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match parts.as_slice() {
        ["play", _] | ["docker", "sessions", _] => method != "DELETE",
        ["docker", "sessions", ..] | ["docker", "emulators", _, "settings"] => true,
        ["games" | "play" | "consoles" | "game-controllers" | "game-profiles" | "game-background" | "game-bezels" | "game-logos", ..]
        | ["items", _, "achievements", ..] => true,
        ["console-art" | "console-photos", _] | ["console-photos", _, "image"] => true,
        _ => false,
    }
}

/// Reads the limits of the person behind a request: none when nobody is signed in.
type LimitsOf = fn(&axum::extract::Request) -> Option<Vec<String>>;

fn limits_of(req: &axum::extract::Request) -> Option<Vec<String>> {
    Some(req.extensions().get::<Cx>()?.person()?.limits.clone())
}

/// Holds every route to the profile's own limits, whatever the server says of the game itself.
async fn only_players(
    axum::extract::State(limits): axum::extract::State<LimitsOf>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if for_players(req.method().as_str(), req.uri().path())
        && let Some(f) = limits(&req).and_then(|l| refused(&l))
    {
        return f.into_response();
    }
    next.run(req).await
}

/// Every route, over the module's state.
pub fn router(app: Arc<App>) -> Router {
    router_for(app, limits_of)
}

/// [`router`], told how to read a person's limits (the tests have no host to say them).
fn router_for(app: Arc<App>, limits: LimitsOf) -> Router {
    Router::new()
        .merge(consoles::routes())
        .merge(console_art::routes())
        .merge(cores::routes())
        .merge(starter::routes())
        .merge(custom::routes())
        .merge(performance::routes())
        .merge(gaming::routes())
        .merge(gaming_settings::routes())
        .merge(play::routes())
        .merge(shots::routes())
        .merge(games::routes())
        .merge(saves::routes())
        .merge(gamefile::routes())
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
        .merge(pcgames::routes())
        .merge(library::routes())
        .merge(listing::routes())
        .merge(convert::routes())
        .merge(sidecar::routes())
        .fallback(no_route)
        .layer(axum::middleware::from_fn_with_state(limits, only_players))
        .with_state(app)
}

/// The operations served as sockets (`x-witty-socket`), registered with `Module::socket` in
/// `main.rs` rather than in [`router`].
#[cfg(test)]
pub const SOCKETS: &[&str] = &["openPlayStreamSocket", "kasmSocket", "desktopSoundSocket", "desktopInputSocket", "openDockerSessionSocket"];

/// The `api.json` operations that have no route yet: (method, path, operationId). The test
/// `every_operation_has_a_route` keeps this list exact.
#[cfg(test)]
pub const PENDING: &[(&str, &str, &str)] = &[];

#[cfg(test)]
mod core_tests;
#[cfg(test)]
mod custom_tests;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod log_tests;
#[cfg(test)]
mod manage_tests;
#[cfg(test)]
mod pages_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod route_tests;
#[cfg(test)]
mod tests;
