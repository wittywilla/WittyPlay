// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The starter games the package comes with (`bundled/<os>-<arch>/starter/`, made by `scripts/starter.mjs`): a few
//! games whose authors let them be passed on, and the core that plays them. Nothing is added until an administrator
//! asks, and what they remove stays removed.

use super::AppState;
use crate::app::App;
use crate::web::{Done, Fail, Who, done};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use witty::host::{HostClient, LibraryNew, PutLibraryFileParams};
use witty::web::{Response, Router, State, get};
use witty::{Cx, Problem};
use wittyplay_core::consoles::by_id;

/// Where the settings keep what was added.
const KEPT: &str = "starter";
/// Set once the package's core has been put in place.
const PLACED: &str = "starterCore";
/// What the library made for the games is called.
pub const LIBRARY: &str = "Starter games";

/// What `index.json` of the package says.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Pack {
    /// The core that plays them.
    pub core: String,
    /// The games.
    pub games: Vec<Game>,
    #[serde(skip)]
    folder: PathBuf,
}

/// One of them.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Game {
    /// Its title.
    pub title: String,
    /// Its file, in `games/`.
    pub file: String,
    /// Its license.
    pub license: String,
}

/// What was added, kept so that it can be taken away again.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Added {
    library: String,
    files: Vec<String>,
    /// The core came with them, so it goes with them.
    core: bool,
}

impl Pack {
    /// The pack of a package's `bundled/<os>-<arch>` folder, when it has one.
    pub fn of(bundled: &Path) -> Option<Pack> {
        let folder = bundled.join("starter");
        let mut pack: Pack = serde_json::from_slice(&std::fs::read(folder.join("index.json")).ok()?).ok()?;
        pack.folder = folder;
        Some(pack).filter(|p| !p.games.is_empty())
    }
}

/// The pack this module's package came with.
pub fn pack(app: &App) -> Option<Pack> {
    Pack::of(app.engine().ok()?.cores.packaged.as_deref()?.parent()?)
}

/// What was added and is still here.
pub fn added(app: &App) -> Option<Added> {
    app.config::<Added>(KEPT).ok().flatten()
}

fn none() -> Fail {
    Fail::not_found("This package of WittyPlay has no starter games.")
}

/// The routes, which the web world uses; the other apps run the commands.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/gaming/starter", get(status).post(add).delete(remove))
}

/// `GET /gaming/starter`: the starter games' titles, none where the package has none, and whether they were added.
async fn status(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(who.admin_only().map(|()| {
        let games: Vec<String> = pack(&app).into_iter().flat_map(|p| p.games).map(|g| g.title).collect();
        (200, serde_json::json!({"games": games, "added": added(&app).is_some()}))
    })))
}

async fn add(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_add(&app, cx.host(), &who).await))
}

async fn remove(State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_remove(&app, cx.host(), &who).await))
}

/// Puts the package's own core in place when nothing here plays its console, so that console is ready from the start
/// with nothing to download or choose. Once only: an administrator who takes the core away keeps it away. A host that
/// won't place it for this caller is asked again the next time.
pub async fn ready(app: &App, host: &HostClient) {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let (Some(pack), Ok(engine), Some(console)) = (pack(app), app.engine(), by_id("gb")) else { return };
    if app.config::<bool>(PLACED).ok().flatten().is_some() || engine.cores.for_console(&console, "").is_some() {
        return;
    }
    engine.native.set(host);
    let (cores, core) = (engine.clone(), pack.core.clone());
    let placed = tokio::task::spawn_blocking(move || cores.cores.install(&core, &AtomicBool::new(false))).await;
    match placed.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())) {
        Ok(_) => {
            // Windows' Smart App Control wouldn't let an unsigned core load: none is better than one that fails.
            let file = engine.cores.dir.join(format!("{}_libretro.dll", pack.core));
            if cfg!(windows) && wittyplay_appcontrol::check_install(&file, "this core", "").is_err() {
                let _ = engine.cores.remove(&pack.core);
            }
            if let Err(e) = app.set_config(PLACED, Some(&true)) {
                tracing::warn!(cat = "games", "{e:?}");
            }
        }
        Err(e) => tracing::info!(cat = "games", "the package's core isn't in place yet: {e}"),
    }
}

/// Adds the games to a library of their own, and the core that plays them when none here does.
pub async fn do_add(app: &App, host: &HostClient, who: &Who) -> Done {
    who.admin_only()?;
    let pack = pack(app).ok_or_else(none)?;
    let engine = app.engine()?;
    let mut kept = added(app).unwrap_or_default();
    let console = by_id("gb").ok_or_else(none)?;
    if engine.cores.for_console(&console, "").is_none() {
        let (status, said) = super::cores::do_install(app, host, who, &pack.core).await?;
        if status != 200 {
            return Ok((status, said));
        }
        kept.core = true;
    }
    let libraries = host.list_libraries().await?.libraries;
    if !libraries.iter().any(|l| l.id == kept.library) {
        let new = LibraryNew { name: LIBRARY.into(), kind: "games".into(), folder: Some(true) };
        kept.library = host.create_library(&new).await?.id;
        kept.files.clear();
    }
    // Kept before the files go in, so that one that fails leaves nothing that can't be taken away.
    app.set_config(KEPT, Some(&kept))?;
    for game in &pack.games {
        if kept.files.contains(&game.file) {
            continue;
        }
        let bytes = std::fs::read(pack.folder.join("games").join(&game.file))
            .map_err(|e| Fail::failed("a starter game can't be read from the package", e))?;
        let length = bytes.len() as u64;
        host.put_library_file(&kept.library, &game.file, &PutLibraryFileParams::default(), length, bytes.into()).await?;
        kept.files.push(game.file.clone());
        app.set_config(KEPT, Some(&kept))?;
    }
    Ok((200, serde_json::json!({"library": kept.library, "games": kept.files.len()})))
}

/// Takes away the games, their library, and the core if it came with them.
pub async fn do_remove(app: &App, host: &HostClient, who: &Who) -> Done {
    who.admin_only()?;
    let Some(kept) = added(app) else { return Ok((200, serde_json::json!({"removed": false}))) };
    // An administrator may have deleted the library or a file already.
    if host.list_libraries().await?.libraries.iter().any(|l| l.id == kept.library) {
        for file in &kept.files {
            if let Err(e) = host.delete_library_file(&kept.library, file).await
                && e.status != 404
            {
                return Err(e.into());
            }
        }
        host.delete_library(&kept.library).await?;
    }
    if kept.core
        && let Some(pack) = pack(app)
        && app.engine()?.cores.find(&pack.core).is_some()
    {
        super::cores::do_remove(app, host, who, &pack.core).await?;
    }
    app.set_config::<Added>(KEPT, None)?;
    Ok((200, serde_json::json!({"removed": true})))
}
