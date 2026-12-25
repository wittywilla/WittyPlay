// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay on its own: `wittyplay-app [game files]` opens its window, or hands the files to the one that is open.
//! The module runs inside the app with no server, and nothing leaves this computer until the person
//! turns on looking games up.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod artwork;
mod kept;
mod logs;
mod parts;
mod play;
mod snapshot;
mod start;
mod starter;
mod window;
mod work;
mod world;

use std::path::{Path, PathBuf};

/// The app's ID on every system.
const ID: &str = "com.wittywilla.wittyplay";
/// What it is called.
const NAME: &str = "WittyPlay";

/// The module that comes with the app: beside the program, or in a Mac app's resources.
fn module() -> PathBuf {
    if let Some(own) = std::env::var_os("WITTYPLAY_MODULE").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return own;
    }
    let program = std::env::current_exe().and_then(|p| p.canonicalize()).unwrap_or_default();
    let beside = program.parent().unwrap_or(Path::new("."));
    let resources = beside.join("../Resources/modules/wittyplay");
    if cfg!(target_os = "macos") && resources.is_dir() { resources } else { beside.join("modules/wittyplay") }
}

fn fails(words: &str) -> ! {
    log::error!("{words}");
    eprintln!("{words}");
    std::process::exit(1);
}

/// A web view can only lie inside the window where windows can place their own parts, which Wayland keeps from them:
/// there the app runs through its X11 bridge, and the games world is in the window.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn in_one_window() {
    use std::os::unix::process::CommandExt;
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if !set("WAYLAND_DISPLAY") || !set("DISPLAY") {
        return;
    }
    let Ok(program) = std::env::current_exe() else { return };
    let error = std::process::Command::new(program)
        .args(std::env::args_os().skip(1))
        .env_remove("WAYLAND_DISPLAY")
        .env("GDK_BACKEND", "x11")
        .exec();
    eprintln!("The app stays as it is: {error}");
}

fn main() {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    in_one_window();
    let Some(data) = witty_app::paths::data(ID, NAME) else {
        fails("The system doesn't say where your files are, so the app can't keep anything.");
    };
    if let Err(e) = std::fs::create_dir_all(&data) {
        fails(&format!("The app can't keep its things in {}: {e}", data.display()));
    }
    if let Some(to) = std::env::var_os(snapshot::FRAME) {
        logs::keep(&data);
        if let Err(e) = snapshot::take(Path::new(&to), module(), data, witty_shell::arguments()) {
            fails(&e);
        }
        return;
    }
    let given: Vec<String> = witty_shell::arguments().iter().map(|p| witty_shell::address(p)).collect();
    if witty_shell::handed_over(&data, &given, witty_shell::opened) {
        return;
    }
    logs::keep(&data);
    let place = kept::Kept::load(&data).window;
    let options = witty_shell::Options {
        own_keys: false,
        size: Some(place.as_ref().map_or((1180.0, 780.0), |w| w.size)),
        position: place.as_ref().and_then(|w| w.position),
        fullscreen: place.is_some_and(|w| w.fullscreen),
        own_frame: false,
    };
    let module = module();
    if let Err(e) = witty_shell::run(NAME, options, move |waker| Box::new(window::Window::new(module, data, waker))) {
        fails(&format!("The window can't open: {e}"));
    }
}
