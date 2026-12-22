// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay-app`: WittyPlay on its own, in a window. See docs/port/wittyplay-app.md.

use std::{process::ExitCode, sync::Arc};
use wittyplay_app::{
    core::{Core, settings_from},
    lock::{Lock, Refused},
    server,
};

const HELP: &str = "wittyplay-app: play your games with WittyPlay, with no WittyMediaServer.

Usage: wittyplay-app [options]
  --data <folder>        where the app keeps its settings and data (default: the system's app data folder)
  --module-dir <folder>  WittyPlay's folder, with witty.json and web/dist (default: found beside the app)
  --module <program>     the WittyPlay module's program (default: found beside the app)
  --no-window            serve the page on this computer only and print its address, with no window
  --check                start everything, check that the host and the module answer, stop, and exit
  --version, --help
The first time, the app asks for a games folder. Change the folders with the folder button.";

/// What the arguments say.
#[derive(Debug, Default)]
struct Args {
    data: Option<String>,
    module_dir: Option<String>,
    module: Option<String>,
    no_window: bool,
    check: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Option<Args>, String> {
    let mut a = Args::default();
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--data" => a.data = Some(value("--data")?),
            "--module-dir" => a.module_dir = Some(value("--module-dir")?),
            "--module" => a.module = Some(value("--module")?),
            "--no-window" => a.no_window = true,
            "--check" => a.check = true,
            "--version" => {
                println!("wittyplay-app {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(None);
            }
            other => return Err(format!("{other} isn't an option; see --help")),
        }
    }
    Ok(Some(a))
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(Some(a)) => a,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wittyplay-app: {e}");
            return ExitCode::from(64);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, why)) => {
            eprintln!("wittyplay-app: {why}");
            ExitCode::from(code)
        }
    }
}

/// Asked to stop by the system: Ctrl+C, or `kill` on a system that has it.
async fn asked_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} },
            Err(_) => drop(tokio::signal::ctrl_c().await),
        }
    }
    #[cfg(not(unix))]
    drop(tokio::signal::ctrl_c().await);
}

fn run(args: &Args) -> Result<(), (u8, String)> {
    let env = |k: &str| std::env::var(k).ok();
    let exe = std::env::current_exe().map_err(|e| (70, e.to_string()))?;
    let cwd = std::env::current_dir().map_err(|e| (70, e.to_string()))?;
    let settings = settings_from(args.data.as_deref(), args.module_dir.as_deref(), args.module.as_deref(), &env, &exe, &cwd)
        .map_err(|e| (78, e.to_string()))?;
    // One running copy at a time, for as long as this program lives.
    let _lock = match Lock::take(&settings.data) {
        Ok(l) => l,
        Err(Refused::Running) => return Err((75, "WittyPlay is already running. Close it first, or use that window.".into())),
        Err(e) => return Err((73, e.to_string())),
    };
    let runtime =
        tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("wittyplay-app").build().map_err(|e| (70, e.to_string()))?;
    let data = settings.data.clone();
    let core: Arc<Core> = runtime.block_on(Core::start(settings)).map_err(|e| (69, e.to_string()))?;
    let server = match runtime.block_on(server::serve(core.clone(), 0)) {
        Ok(s) => s,
        Err(e) => {
            runtime.block_on(core.stop());
            return Err((69, e.to_string()));
        }
    };
    let outcome = if args.check {
        check(&runtime, &core, &server)
    } else if args.no_window || !cfg!(feature = "window") {
        println!("WittyPlay is at {}", server.url);
        runtime.block_on(asked_to_stop());
        Ok(())
    } else {
        open_window(&runtime, &server, &data)
    };
    // Whatever ended it, the games, the module and the host stop before the program does.
    server.stop();
    runtime.block_on(core.stop());
    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
    outcome
}

/// `--check`: the host and the module answer.
fn check(runtime: &tokio::runtime::Runtime, core: &Arc<Core>, server: &server::Server) -> Result<(), (u8, String)> {
    let health = runtime.block_on(core.health()).map_err(|p| (69, p.to_string()))?;
    println!("ok {} at {}", health, server.address);
    Ok(())
}

#[cfg(feature = "window")]
fn open_window(runtime: &tokio::runtime::Runtime, server: &server::Server, data: &std::path::Path) -> Result<(), (u8, String)> {
    use wittyplay_app::window;
    window::run(&server.url, &data.join("webview"), |handle| {
        // A request to stop from the system closes the window, which ends the loop.
        runtime.spawn(async move {
            asked_to_stop().await;
            handle.quit();
        });
    })
    .map_err(|e| (70, e))
}

#[cfg(not(feature = "window"))]
fn open_window(_: &tokio::runtime::Runtime, _: &server::Server, _: &std::path::Path) -> Result<(), (u8, String)> {
    Err((70, "this build has no window".into()))
}
