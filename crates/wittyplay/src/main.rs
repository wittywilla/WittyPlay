// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay, the games module for WittyMediaServer (module API 7). The server passes its routes on
//! at /api/v2/modules/wittyplay/..., once someone is signed in; everything a person may see is asked of
//! the server as that person.

mod api;
mod app;
mod beside;
mod bios;
mod brand;
mod check;
mod common;
mod consoles;
mod custom;
mod decide;
mod details;
mod encoders;
mod engine;
mod fetch;
mod files;
mod gameindex;
mod gameindex_shape;
mod gameitem;
mod lifecycle;
#[cfg(test)]
mod log;
#[cfg(test)]
mod manifest_tests;
mod meta_sources;
mod net;
mod online;
mod personal;
mod planner;
mod platforms;
mod play;
mod rooms;
mod scan_hooks;
mod scans;
mod schema;
mod settings;
mod sidecar;
mod sources;
mod standalone;
mod stderr_log;
mod tasks;
#[cfg(test)]
mod testhost;
mod weak;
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
    // Started again with the archive worker's argument, this program is the worker and never gets further.
    wittyplay_archive::worker_main();
    stderr_log::init();
    let mut app = App::new(witty::data());
    app.options.fetch = Some(net::shared());
    let app = Arc::new(app);
    let started = app.clone();
    let busy = app.clone();
    let on_settings = app.clone();
    let on_scan = app.clone();
    let scan_began = app.clone();
    let scan_moved = app.clone();
    let task_cancelled = app.clone();
    let on_library = app.clone();
    let on_item = app.clone();
    let added = app.clone();
    let changed = app.clone();
    let describing = app.clone();
    let scanning = app.clone();
    let looking_at = app.clone();
    let in_room = app.clone();
    let stopped = app.clone();
    let deleted = app.clone();
    let socket = app.clone();
    let kasm = app.clone();
    let sound = app.clone();
    let pads = app.clone();
    let relayed = app.clone();
    let ending = app.clone();
    let checking = app.clone();
    // What an earlier run left behind is found and removed once the module is up.
    let starting = app.clone();
    tokio::spawn(async move {
        if let Ok(d) = starting.play.docker(&starting) {
            d.startup().await;
        }
    });
    // The SDK keeps one handler per hook and per event, so each does every group's part.
    let code = api::commands::register(sources::register(Module::new(), &app), &app)
        .routes(api::router(app))
        .start(move |cx| {
            // Custom consoles are known from the start: the scanner asks the table about them.
            consoles::refresh_console_names(&started);
            custom::publish_custom_consoles(&started);
            let app = started.clone();
            let host = cx.host().clone();
            let module_host = cx.host_as_module().clone();
            // Games run in rooms the server makes, asked for as the module itself.
            if let Some(dir) = app.dir.clone() {
                let _ = app.host_rooms.set(std::sync::Arc::new(rooms::HostRooms::new(module_host.clone(), dir)));
            }
            async move {
                if let Some(r) = app.rooms()
                    && let Err(why) = r.support().await
                {
                    tracing::warn!(cat = "games", "{why}");
                }
                let module_host_for_core = module_host.clone();
                // The details worker, and what the host says about native code, asked once now so
                // what lists approved cores knows.
                let w = worker::Worker::new(app.clone(), module_host, tokio::runtime::Handle::current(), net::shared(), None);
                if app.worker_slot().set(w.clone()).is_ok() {
                    w.kick();
                }
                let _ = custom::custom_allowed(&app, &host).await;
                api::starter::ready(&app, &module_host_for_core).await;
                api::library::regions::use_orders(&app, &host).await;
                meta_sources::use_wikidata(&app, &host).await;
                bios::look_in_folder(&app, &host).await;
                Ok(())
            }
        })
        .scan_identify_batch(move |cx, b| scan_hooks::on_batch(scanning.clone(), cx, b))
        .identify(move |cx, f| scan_hooks::on_file(looking_at.clone(), cx, f))
        .describe(move |cx, d| scan_hooks::on_describe(describing.clone(), cx, d))
        .busy(move || {
            // A game being played, by a core or in a container, a scan, or the details worker at work.
            busy.worker().is_some_and(|w| w.busy())
                || busy.hooks.busy()
                || busy.play.manager.count() > 0
                || busy.play.fetching()
                || busy.play.docker_if_made().is_some_and(|d| d.count() > 0)
        })
        .event(events::SETTINGS_CHANGED, move |cx, _| {
            on_settings.settings.forget();
            if let Some(w) = on_settings.worker() {
                w.kick(); // a key given meanwhile is read, and games asked again
            }
            let (app, host) = (on_settings.clone(), cx.host_as_module().clone());
            async move {
                api::library::regions::use_orders(&app, &host).await;
                meta_sources::use_wikidata(&app, &host).await;
                bios::look_in_folder(&app, &host).await;
                Ok(())
            }
        })
        .event(events::LIBRARY_SCAN_STARTED, move |_, e| {
            scan_began.scans.on_progress(&e.data);
            async { Ok(()) }
        })
        .event(events::LIBRARY_SCAN_PROGRESS, move |_, e| {
            scan_moved.scans.on_progress(&e.data);
            async { Ok(()) }
        })
        .event(events::TASK_CANCELLED, move |_, e| {
            task_cancelled.tasks.on_cancelled(&e.data);
            async { Ok(()) }
        })
        .event(events::LIBRARY_SCAN_FINISHED, move |cx, e| {
            on_scan.scans.on_finished(&e.data);
            gameindex::on_scan_finished(&on_scan, &e.data); // the games index is read whole again when next needed
            let (app, host) = (on_scan.clone(), cx.host_as_module().clone());
            async move {
                if scan_hooks::finish(&app, &e.data).await {
                    bios::look_in_folder(&app, &host).await;
                }
                if let Some(w) = app.worker() {
                    w.prune_soon();
                    w.kick();
                }
                Ok(())
            }
        })
        .event(events::LIBRARY_REMOVED, move |_, e| {
            gameindex::on_library_removed(&on_library, &e.data);
            lifecycle::library_removed(&on_library, &e.data);
            if let Some(id) = e.data["library"].as_str().and_then(|l| l.parse().ok()) {
                api::library::regions::forget_library(&on_library, id);
                api::library::console_choice::forget_library(&on_library, id);
            }
            if let Some(w) = on_library.worker() {
                w.prune_soon();
            }
            async { Ok(()) }
        })
        .event(events::LIBRARY_ITEM_ADDED, move |cx, e| {
            let (app, host) = (added.clone(), cx.host_as_module().clone());
            async move {
                gameindex::on_item_changed(&app, &host, &e.data).await;
                Ok(())
            }
        })
        .event(events::LIBRARY_ITEM_CHANGED, move |cx, e| {
            let (app, host) = (changed.clone(), cx.host_as_module().clone());
            async move {
                gameindex::on_item_changed(&app, &host, &e.data).await;
                Ok(())
            }
        })
        .event(events::LIBRARY_ITEM_REMOVED, move |_, e| {
            gameindex::on_item_removed(&on_item, &e.data);
            lifecycle::item_removed(&on_item, &e.data);
            if let Some(w) = on_item.worker() {
                w.prune_soon();
            }
            async { Ok(()) }
        })
        .event(events::ROOM_ENDED, move |_, e| {
            if let Some(r) = in_room.host_rooms.get() {
                r.on_ended(&e.data);
            }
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
        .doctor(move |_| {
            let app = checking.clone();
            async move { Ok(play::docker::status::doctor(&app).await) }
        })
        .socket("openPlayStreamSocket", move |cx, s| api::play::play_socket(socket.clone(), cx, s))
        .socket("kasmSocket", move |cx, s| api::emulators::kasm_socket(kasm.clone(), cx, s))
        .socket("desktopSoundSocket", move |cx, s| api::emulators::desktop_sound_socket(sound.clone(), cx, s))
        .socket("openDockerSessionSocket", move |cx, s| api::emulators::docker_stream_socket(relayed.clone(), cx, s))
        .socket("desktopInputSocket", move |cx, s| api::emulators::desktop_input_socket(pads.clone(), cx, s))
        .run()
        .await;
    ending.play.manager.stop_all().await;
    if let Some(d) = ending.play.docker_if_made() {
        d.stop_all().await;
    }
    if let Some(w) = ending.worker() {
        w.stop();
    }
    code
}
