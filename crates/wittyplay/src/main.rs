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
mod files;
mod lifecycle;
mod play;
mod schema;
mod settings;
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
    // Started again with the archive worker's argument, this program is the worker and never gets further.
    wittyplay_archive::worker_main();
    let app = Arc::new(App::new(witty::data()));
    let changed = app.clone();
    let stopped = app.clone();
    let deleted = app.clone();
    let socket = app.clone();
    let kasm = app.clone();
    let ending = app.clone();
    // What an earlier run left behind is found and removed once the module is up.
    let starting = app.clone();
    tokio::spawn(async move {
        if let Ok(d) = starting.play.docker(&starting) {
            d.startup().await;
        }
    });
    let code = Module::new()
        .routes(api::router(app))
        .event(events::SETTINGS_CHANGED, move |_, _| {
            changed.settings.forget();
            async { Ok(()) }
        })
        .event(events::SESSION_STOPPED, move |_, e| {
            lifecycle::session_stopped(&stopped, &e.data);
            async { Ok(()) }
        })
        .event(events::USER_DELETED, move |_, e| {
            lifecycle::user_deleted(&deleted, &e.data);
            async { Ok(()) }
        })
        .socket("openPlayStreamSocket", move |cx, s| api::play::play_socket(socket.clone(), cx, s))
        .socket("kasmSocket", move |cx, s| api::emulators::kasm_socket(kasm.clone(), cx, s))
        .run()
        .await;
    if let Some(d) = ending.play.docker_if_made() {
        d.stop_all().await;
    }
    code
}
