// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's own patches for a game, IPS and BPS (Go's api/patches.go). Listed in
//! `wittyplay_patches`, the files in their folder for that game (`<game dir>/patches`, under
//! numbers), applied to a copy of the game when it starts.

use super::AppState;
use crate::app::App;
use crate::common::{bool_int, clean_upload_name, item_number, personal_game, read_json, take_upload_slot, write_file_atomic};
use crate::web::{Done, Fail, Who, done, first, path_int};
use bytes::Bytes;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::sync::Semaphore;
use witty::host::HostClient;
use witty::web::{Path, Query, Response, Router, State, get, put};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/games/{id}/patches", get(list).post(add)).route("/games/{id}/patches/{patch}", put(change).delete(delete))
}

/// How many patches one game may have for one person.
pub const MAX_GAME_PATCHES: i64 = 16;

/// What one account's imports and patches can bring the files it keeps for its games up to, across
/// all of them (the server's limit; a test lowers it).
pub static MAX_ACCOUNT_GAME_BYTES: AtomicI64 = AtomicI64::new(10 << 30);

/// A patch file of a person's own for one game.
#[derive(Debug, Clone, Serialize)]
pub struct GamePatch {
    /// Its number.
    pub id: i64,
    /// What it's called.
    pub name: String,
    /// `ips` or `bps`.
    pub kind: String,
    /// Bytes.
    pub size: i64,
    /// Turned on.
    pub enabled: bool,
    /// When it was added.
    #[serde(rename = "createdAt")]
    pub created_at: i64,
}

fn fail(e: impl std::fmt::Display) -> Fail {
    Fail::new(500, "PLAY500", e.to_string())
}

fn game_id(s: &str) -> Result<i64, Fail> {
    path_int(s, "id").map_err(|_| Fail::not_found("not found"))
}

/// A person's folder of patches for a game.
pub fn patch_dir(app: &App, user: i64, item: i64) -> Result<PathBuf, Fail> {
    Ok(app.person_game_dir(user, item)?.join("patches"))
}

/// One patch's file in that folder.
pub fn patch_file(dir: &FsPath, id: i64) -> PathBuf {
    dir.join(format!("p{id}.patch"))
}

/// A person's patches for a game, in the order they apply.
pub fn game_patches(app: &App, user: i64, item: i64) -> Result<Vec<GamePatch>, Fail> {
    let db = app.db()?;
    let c = db.lock();
    let mut st = c
        .prepare("SELECT id, name, kind, size, enabled, created_at FROM wittyplay_patches WHERE user_id = ? AND item_id = ? ORDER BY id")
        .map_err(fail)?;
    st.query_map(params![user, item], |r| {
        Ok(GamePatch {
            id: r.get(0)?,
            name: r.get(1)?,
            kind: r.get(2)?,
            size: r.get(3)?,
            enabled: r.get::<_, i64>(4)? != 0,
            created_at: r.get(5)?,
        })
    })
    .and_then(|r| r.collect())
    .map_err(fail)
}

/// Records one, turned on, and says its number: the count and the adding are one statement, so
/// requests arriving together can't all fit in the last place. `None` when the game has too many.
fn add_game_patch(app: &App, user: i64, item: i64, name: &str, kind: &str, size: i64) -> Result<Option<i64>, Fail> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let db = app.db()?;
    let c = db.lock();
    let n = c
        .execute(
            "INSERT INTO wittyplay_patches(user_id, item_id, name, kind, size, enabled, created_at)
             SELECT ?,?,?,?,?,1,? WHERE (SELECT COUNT(*) FROM wittyplay_patches WHERE user_id = ? AND item_id = ?) < ?",
            params![user, item, name, kind, size, now, user, item, MAX_GAME_PATCHES],
        )
        .map_err(fail)?;
    Ok((n > 0).then(|| c.last_insert_rowid()))
}

/// Says whether this much more fits in what an account may keep for its games.
fn account_game_room(app: &App, user: i64, size: i64) -> Result<(), Fail> {
    fn walk(p: &FsPath, n: &mut i64) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path(), n),
                Ok(t) if t.is_file() => *n += e.metadata().map_or(0, |m| m.len() as i64),
                _ => {}
            }
        }
    }
    let mut n = size;
    walk(&app.data_dir()?.join("saves").join(format!("u{user}")), &mut n);
    let most = MAX_ACCOUNT_GAME_BYTES.load(Ordering::Relaxed);
    if n <= most {
        return Ok(());
    }
    Err(Fail::new(
        409,
        "PLAY409",
        format!("your saved games and patches have reached the {} GB this server allows for each person. Delete some first", most >> 30),
    ))
}

/// GET /games/{id}/patches
pub async fn do_list(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    let it = personal_game(host, game_id(id)?).await?;
    Ok((200, json!(game_patches(app, who.id, item_number(&it))?)))
}

/// POST /games/{id}/patches?name=: a patch changes what a core is given to run, so that's for
/// grown-up accounts (an administrator or an adult; never a Kids profile or a guest).
pub async fn do_add(app: &App, host: &HostClient, who: &Who, id: &str, q: &[(String, String)], body: &[u8]) -> Done {
    if !who.admin && who.profile != "adult" && !who.profile.is_empty() {
        return Err(Fail::new(403, "PLAY403", "this profile can't add patches"));
    }
    let it = personal_game(host, game_id(id)?).await?;
    let item = item_number(&it);
    let too_many = || Fail::new(409, "PLAY409", format!("a game can have {MAX_GAME_PATCHES} patches at most; remove one first"));
    if game_patches(app, who.id, item)?.len() as i64 >= MAX_GAME_PATCHES {
        return Err(too_many());
    }
    let _slot = take_upload_slot()?;
    if body.len() > wittyplay_patch::MAX_PATCH {
        return Err(Fail::new(413, "PLAY413", format!("this patch is too large: {} MB at most", wittyplay_patch::MAX_PATCH >> 20)));
    }
    let kind = wittyplay_patch::detect(body).map_err(|e| Fail::new(422, "PLAY422", e.to_string()))?;
    account_game_room(app, who.id, body.len() as i64)?;
    let name = clean_upload_name(first(q, "name").unwrap_or(""), &format!("patch.{kind}"));
    let dir = patch_dir(app, who.id, item)?;
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let pid = add_game_patch(app, who.id, item, &name, kind, body.len() as i64)?.ok_or_else(too_many)?;
    if let Err(e) = write_file_atomic(&patch_file(&dir, pid), body) {
        let _ = app.db()?.lock().execute("DELETE FROM wittyplay_patches WHERE id = ?", [pid]);
        return Err(fail(e));
    }
    Ok((201, json!(game_patches(app, who.id, item).unwrap_or_default())))
}

/// PUT /games/{id}/patches/{patch} {enabled}
pub async fn do_put(app: &App, host: &HostClient, who: &Who, id: &str, patch: &str, body: &[u8]) -> Done {
    let it = personal_game(host, game_id(id)?).await?;
    let pid = path_int(patch, "patch").map_err(|_| Fail::not_found("not found"))?;
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct B {
        enabled: bool,
    }
    let b: B = read_json(body, 4 << 10, "this can't be read")?;
    let n = app
        .db()?
        .lock()
        .execute(
            "UPDATE wittyplay_patches SET enabled = ? WHERE id = ? AND user_id = ? AND item_id = ?",
            params![bool_int(b.enabled), pid, who.id, item_number(&it)],
        )
        .map_err(fail)?;
    if n == 0 {
        return Err(Fail::not_found("not found"));
    }
    Ok((200, json!({"ok": true})))
}

/// DELETE /games/{id}/patches/{patch}
pub async fn do_delete(app: &App, host: &HostClient, who: &Who, id: &str, patch: &str) -> Done {
    let it = personal_game(host, game_id(id)?).await?;
    let pid = path_int(patch, "patch").map_err(|_| Fail::not_found("not found"))?;
    let item = item_number(&it);
    let n = app
        .db()?
        .lock()
        .execute("DELETE FROM wittyplay_patches WHERE id = ? AND user_id = ? AND item_id = ?", params![pid, who.id, item])
        .map_err(fail)?;
    if n == 0 {
        return Err(Fail::not_found("not found"));
    }
    let _ = std::fs::remove_file(patch_file(&patch_dir(app, who.id, item)?, pid));
    Ok((200, json!({"ok": true})))
}

/// Takes an account's patch files away with the account (the rows go with its other rows).
pub fn forget_user(app: &App, user: i64) {
    let Ok(base) = app.data_dir().map(|d| d.join("saves").join(format!("u{user}"))) else { return };
    let Ok(rd) = std::fs::read_dir(base) else { return };
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().starts_with('i') {
            let _ = std::fs::remove_dir_all(e.path().join("patches"));
        }
    }
}

/// A game ready to start with a person's patches applied: the file to use, and the notices to show.
pub struct Patched {
    /// The game's file to give the core: the original, or a patched copy.
    pub rom: PathBuf,
    /// A folder to remove when the game ends, when a copy was made.
    pub cleanup: Option<PathBuf>,
    /// What the person is told.
    pub notices: Vec<String>,
}

static PATCH_SLOT: Semaphore = Semaphore::const_new(1);

/// Makes a patched copy of a game for this session when its player has patches turned on. The
/// original is never touched. A patch that won't apply leaves the game unpatched and playable,
/// with a notice saying so.
pub async fn patch_rom(app: &App, user: i64, item: i64, rom: &FsPath) -> Patched {
    let plain = |notices: Vec<String>| Patched { rom: rom.to_path_buf(), cleanup: None, notices };
    let Ok(list) = game_patches(app, user, item) else { return plain(vec![]) };
    let on: Vec<_> = list.into_iter().filter(|p| p.enabled).collect();
    if on.is_empty() {
        return plain(vec![]);
    }
    let ext = rom.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    if matches!(ext.as_str(), ".cue" | ".m3u" | ".gdi" | ".chd" | ".pbp" | ".iso") {
        return plain(vec!["Patches only work on games that are a single file, so this one started unpatched.".into()]);
    }
    // A game and its patched copy are both in memory here, so only one at a time.
    let Ok(_slot) = PATCH_SLOT.acquire().await else { return plain(vec![]) };
    match std::fs::metadata(rom) {
        Ok(m) if m.len() as usize <= wittyplay_patch::MAX_OUTPUT => {}
        _ => return plain(vec!["This game is too large to patch, so it started unpatched.".into()]),
    }
    let Ok(mut data) = std::fs::read(rom) else {
        return plain(vec!["This game couldn't be read to patch it, so it started unpatched.".into()]);
    };
    let Ok(dir) = patch_dir(app, user, item) else { return plain(vec![]) };
    let (mut notices, mut applied) = (vec![], 0);
    for p in &on {
        let res = std::fs::read(patch_file(&dir, p.id))
            .map_err(|e| e.to_string())
            .and_then(|b| wittyplay_patch::apply(&data, &b).map_err(|e| e.to_string()));
        match res {
            Ok(out) => {
                data = out;
                applied += 1;
            }
            Err(e) => notices.push(format!("The patch {} wasn’t applied: {e}.", p.name)),
        }
    }
    if applied == 0 {
        return plain(notices);
    }
    let nowhere = "There was nowhere to put the patched game, so it started unpatched.";
    let Ok(root) = app.data_dir().map(|d| d.join("tmp")) else { return plain(notices) };
    let made = std::fs::create_dir_all(&root).and_then(|()| tempfile::Builder::new().prefix("rom-").tempdir_in(&root));
    let Ok(tmp) = made else {
        notices.push(nowhere.into());
        return plain(notices);
    };
    let tmp = tmp.keep();
    let out = tmp.join(format!("game{ext}"));
    if std::fs::write(&out, &data).is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
        notices.push("The patched game couldn't be written, so it started unpatched.".into());
        return plain(notices);
    }
    Patched { rom: out, cleanup: Some(tmp), notices }
}

async fn list(State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    Ok(done(do_list(&app, cx.host(), &Who::of(&cx)?, &id).await))
}
async fn add(
    State(app): AppState,
    cx: Cx,
    Path(id): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Problem> {
    Ok(done(do_add(&app, cx.host(), &Who::of(&cx)?, &id, &q, &body).await))
}
async fn change(State(app): AppState, cx: Cx, Path((id, p)): Path<(String, String)>, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_put(&app, cx.host(), &Who::of(&cx)?, &id, &p, &body).await))
}
async fn delete(State(app): AppState, cx: Cx, Path((id, p)): Path<(String, String)>) -> Result<Response, Problem> {
    Ok(done(do_delete(&app, cx.host(), &Who::of(&cx)?, &id, &p).await))
}
