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
mod brand;
mod details;
mod egress;
mod gameitem;
mod scan_hooks;
mod schema;
mod settings;
mod sources;
#[cfg(test)]
mod testhost;
mod web;
mod worker;
#[cfg(test)]
mod worker_tests;

use app::App;
use std::sync::Arc;
use witty::{Module, events};

// One thread is enough for a module that mostly waits; the games themselves run in their own
// processes. The game details worker has a thread of its own, asleep until there is work.
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let app = Arc::new(App::new(witty::data()));
    let started = app.clone();
    let busy = app.clone();
    let on_settings = app.clone();
    let on_scan = app.clone();
    let on_item = app.clone();
    let describing = app.clone();
    Module::new()
        .routes(api::router(app))
        .start(move |cx| {
            let app = started.clone();
            let host = cx.host_as_module().clone();
            async move {
                let w = worker::Worker::new(app.clone(), host, tokio::runtime::Handle::current(), egress::Egress::new(), None);
                if app.worker_slot().set(w.clone()).is_ok() {
                    w.kick();
                }
                Ok(())
            }
        })
        .identify(|_, i| async move { Ok(scan_hooks::identify(&i)) })
        .describe(move |cx, d| scan_hooks::on_describe(describing.clone(), cx, d))
        .busy(move || busy.worker().is_some_and(|w| w.busy()))
        .event(events::SETTINGS_CHANGED, move |_, _| {
            on_settings.settings.forget();
            if let Some(w) = on_settings.worker() {
                w.kick(); // a key given meanwhile is read, and games asked again
            }
            async { Ok(()) }
        })
        .event(events::LIBRARY_SCAN_FINISHED, move |_, _| {
            if let Some(w) = on_scan.worker() {
                w.prune_soon();
                w.kick();
            }
            async { Ok(()) }
        })
        .event(events::LIBRARY_REMOVED, {
            let app = on_item.clone();
            move |_, _| {
                if let Some(w) = app.worker() {
                    w.prune_soon();
                }
                async { Ok(()) }
            }
        })
        .event(events::LIBRARY_ITEM_REMOVED, move |_, _| {
            if let Some(w) = on_item.worker() {
                w.prune_soon();
            }
            async { Ok(()) }
        })
        .run()
        .await
}
