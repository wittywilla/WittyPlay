// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! "Play something now": the free games that come with the app go into a folder of its own, with the core that plays
//! them. Removed, they stay removed, and the offer doesn't come back.

use crate::work::call;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use witty_api::host::ListItemsParams;
use witty_app::App;

/// What the start page offers about them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Starter {
    /// Nothing: the package has none, or they were removed.
    #[default]
    No,
    /// They can be added.
    Offered,
    /// They are here, and can be removed.
    Added,
}

/// The folder the games are copied to.
pub fn folder(data: &Path) -> PathBuf {
    data.join("Starter games")
}

fn removed(data: &Path) -> PathBuf {
    data.join("starter-games-removed")
}

/// The module's starter pack for this system.
fn pack(module: &Path) -> PathBuf {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "arm" => "armv7",
        _ => "x64",
    };
    module.join("bundled").join(format!("{}-{arch}", std::env::consts::OS)).join("starter")
}

fn index(module: &Path) -> Option<(String, Vec<String>)> {
    let index: Value = serde_json::from_slice(&std::fs::read(pack(module).join("index.json")).ok()?).ok()?;
    let files = index["games"].as_array()?.iter().filter_map(|g| g["file"].as_str().map(str::to_owned)).collect::<Vec<_>>();
    Some((index["core"].as_str()?.to_owned(), files)).filter(|(_, f)| !f.is_empty())
}

/// What to offer. `added`: their folder is one of the app's. `others`: there are folders of the person's own.
pub fn state(module: &Path, data: &Path, added: bool, others: bool) -> Starter {
    if added {
        Starter::Added
    } else if others || removed(data).exists() || index(module).is_none() {
        Starter::No
    } else {
        Starter::Offered
    }
}

/// Adds them, and gives the place to go: the first game, or their folder's library while it is still being read.
pub async fn add(app: App, module: PathBuf, data: PathBuf) -> Result<String, String> {
    let (core, files) = index(&module).ok_or("This copy of the app has no starter games.")?;
    call(&app, "POST", &format!("/gaming/cores/{core}/install"), None).await.map_err(|r| r.words)?;
    let to = folder(&data);
    let copied = std::fs::create_dir_all(&to)
        .and_then(|()| files.iter().try_for_each(|f| std::fs::copy(pack(&module).join("games").join(f), to.join(f)).map(drop)));
    copied.map_err(|e| format!("The starter games can't be copied: {e}"))?;
    if !app.folders().iter().any(|f| f.path == to) {
        app.add_folder("Starter games", "", &to)?;
    }
    let library = witty_host::folder_library_id(&to);
    let ask = ListItemsParams { library: Some(library.clone()), ..Default::default() };
    for _ in 0..100 {
        let found = app.host().client(Some(app.person())).list_items(&ask).await.ok();
        let first = found
            .as_ref()
            .and_then(|p| p.items.iter().find(|i| i.module_kind.is_some() && i.files.iter().any(|f| f.path.ends_with(&files[0]))));
        if let Some(game) = first {
            return Ok(format!("/play/{}", game.id));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(format!("/library/{library}"))
}

/// Takes them away: the folder, the copies and the core.
pub async fn remove(app: App, module: PathBuf, data: PathBuf) -> Result<(), String> {
    std::fs::write(removed(&data), b"").map_err(|e| format!("That can't be kept: {e}"))?;
    let to = folder(&data);
    app.remove_folder(&to)?;
    if let Some((core, files)) = index(&module) {
        // Only the copies the app made; anything else someone put in the folder stays.
        files.iter().for_each(|f| _ = std::fs::remove_file(to.join(f)));
        _ = std::fs::remove_dir(&to);
        call(&app, "DELETE", &format!("/gaming/cores/{core}"), None).await.map_err(|r| r.words)?;
    }
    Ok(())
}
