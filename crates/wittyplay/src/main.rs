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
mod bios;
mod common;
mod consoles;
mod custom;
mod decide;
mod engine;
mod fetch;
mod files;
mod hooks;
mod lifecycle;
mod log;
mod personal;
mod platforms;
mod play;
mod schema;
mod settings;
mod sources;
mod standalone;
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
    let mut app = App::new(witty::data());
    app.options.fetch = Some(fetch::PublicFetch::new());
    let app = Arc::new(app);
    let changed = app.clone();
    let scanned = app.clone();
    let started = app.clone();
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
    let code = sources::register(Module::new(), &app)
        .routes(api::router(app))
        .event(events::SETTINGS_CHANGED, move |_, _| {
            changed.settings.forget();
            async { Ok(()) }
        })
        // After a scan, and when the module starts, every games library's BIOS folders are looked
        // through (Go's scan.finished and server.started), and the console names are read.
        .event(events::LIBRARY_SCAN_FINISHED, move |_, _| {
            scanned.sweep_bios(true);
            async { Ok(()) }
        })
        .start(move |cx| {
            consoles::refresh_console_names(&started);
            started.sweep_bios(true);
            // Custom consoles are known from the start: the scanner asks the table about them. What
            // the host says about native code is asked once now, so what lists approved cores knows.
            custom::publish_custom_consoles(&started);
            let (app, host) = (started.clone(), cx.host().clone());
            async move {
                let _ = custom::custom_allowed(&app, &host).await;
                Ok(())
            }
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
