// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay, the games module for WittyMediaServer (module API 7). The server passes its routes on
//! at /api/modules/wittyplay/..., once someone is signed in; everything a person may see is asked of
//! the server as that person.

// While the route groups are ported, some shared parts have no caller yet. Remove this allow when
// `api::PENDING` is empty.
#![allow(dead_code)]

mod api;
mod app;
mod common;
mod hooks;
mod log;
mod personal;
mod schema;
mod settings;
mod sources;
#[cfg(test)]
mod testhost;
mod web;

use app::App;
use std::sync::Arc;
use witty::{Module, events};

// One thread is enough for a module that mostly waits; the games themselves run in their own
// processes.
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let app = Arc::new(App::new(witty::data()));
    let changed = app.clone();
    let module = sources::register(Module::new(), &app);
    module
        .routes(api::router(app))
        .event(events::SETTINGS_CHANGED, move |_, _| {
            changed.settings.forget();
            async { Ok(()) }
        })
        .run()
        .await
}
