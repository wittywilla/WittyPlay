// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the tests of the play routes share: a server's host API as much as starting and playing games asks of it: items with their files, the sessions it's told of, its accounts. Nothing here touches the
//! network or makes a sound.

use crate::app::App;
use crate::web::Who;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use witty::Problem;
use witty::host::{
    Allowed, AllowedRequest, AuditEntry, GetItemParams, HostApi, HostClient, Item, ItemFile, PlayChange, PlaySession, PlayStart, User,
    Users,
};

/// What the fake server saw and says.
#[derive(Default)]
pub struct Live {
    /// Items by id.
    pub items: Mutex<HashMap<String, Item>>,
    /// Items nobody may open, by id.
    pub hidden: Mutex<Vec<String>>,
    /// Sessions the server was asked to start.
    pub started: Mutex<Vec<PlayStart>>,
    /// Sessions the server was told ended.
    pub ended: Mutex<Vec<String>>,
    /// Audit rows written.
    pub audits: Mutex<Vec<AuditEntry>>,
    /// The accounts, when a test names its own (otherwise a few fixed ones).
    pub users: Mutex<Vec<User>>,
    /// Items one person may not open: (person, item).
    pub hidden_for: Mutex<Vec<(i64, String)>>,
    /// The server says no to the next game (time is up).
    pub refuse: std::sync::atomic::AtomicBool,
}

/// The fake as a host API.
#[derive(Clone)]
pub struct LiveHost(pub Arc<Live>);

impl HostApi for LiveHost {
    type Ctx = ();

    async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
        if self.0.hidden.lock().unwrap_or_else(PoisonError::into_inner).contains(&id) {
            return Err(Problem::new(404, "WM404", "no such item", "no such item"));
        }
        self.0
            .items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
            .ok_or_else(|| Problem::new(404, "WM404", "no such item", "no such item"))
    }

    async fn start_session(&self, (): (), body: PlayStart) -> Result<PlaySession, Problem> {
        if self.0.refuse.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Problem::new(403, "WM403", "time is up", "time is up"));
        }
        let mut s = self.0.started.lock().unwrap_or_else(PoisonError::into_inner);
        s.push(body);
        Ok(PlaySession { session: format!("h{}", s.len()) })
    }

    async fn change_session(&self, (): (), _: String, _: PlayChange) -> Result<(), Problem> {
        Ok(())
    }

    async fn end_session(&self, (): (), id: String) -> Result<(), Problem> {
        self.0.ended.lock().unwrap_or_else(PoisonError::into_inner).push(id);
        Ok(())
    }

    async fn list_users(&self, (): ()) -> Result<Users, Problem> {
        let own = self.0.users.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if !own.is_empty() {
            return Ok(Users { users: own });
        }
        let u = |id: i64, name: &str, admin| User { id: id.to_string(), name: name.into(), admin, avatar: None };
        Ok(Users { users: vec![u(1, "owner", true), u(3, "willow", false), u(4, "kit", false), u(9, "pat", false)] })
    }

    async fn items_allowed(&self, (): (), body: AllowedRequest) -> Result<Allowed, Problem> {
        let hidden = self.0.hidden.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let hidden_for = self.0.hidden_for.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Ok(Allowed {
            allowed: body
                .items
                .iter()
                .map(|i| !hidden.contains(i) && !hidden_for.contains(&(body.person.parse().unwrap_or(0), i.clone())))
                .collect(),
        })
    }

    async fn add_audit(&self, (): (), body: AuditEntry) -> Result<(), Problem> {
        self.0.audits.lock().unwrap_or_else(PoisonError::into_inner).push(body);
        Ok(())
    }
}

/// A game on a console, with one file.
pub fn game(id: i64, console: &str, path: &str) -> Item {
    Item {
        id: id.to_string(),
        library: "games".into(),
        kind: "game".into(),
        module: Some("wittyplay".into()),
        module_kind: Some("game".into()),
        title: format!("Game {id}"),
        files: vec![ItemFile {
            index: 0,
            name: path.rsplit('/').next().unwrap_or("").into(),
            path: path.into(),
            size: 1,
            mime: None,
            ..Default::default()
        }],
        fields: [("wittyplay.console".to_string(), console.into())].into(),
        ..Item::default()
    }
}

/// An app over a folder of its own, a fake server holding these games, and the client of it. Keep the folders for
/// as long as they are used.
pub async fn setup(items: Vec<Item>) -> (tempfile::TempDir, tempfile::TempDir, App, HostClient, LiveHost) {
    let data = tempfile::tempdir().unwrap();
    let app = App::new(Some(data.path().to_path_buf()));
    let live = LiveHost(Arc::new(Live::default()));
    for it in items {
        live.0.items.lock().unwrap().insert(it.id.clone(), it);
    }
    let (dir, host) = crate::testhost::serve(live.clone()).await;
    (data, dir, app, host, live)
}

/// The game runner, with its built-in test core.
pub(crate) fn runner() -> String {
    wittyplay_testbins::program("wittyplay-runner", "wittyplay-game-runner").to_string_lossy().into_owned()
}

/// Lets the app's games run on the real runner and its built-in test core, drawn by the processor only (no FFmpeg
/// needed), on this machine alone.
pub fn run_games(app: &App) {
    let runner = runner();
    app.play.manager.configure(|c| {
        c.rooms = Some(wittyplay_stream::direct::DirectRooms::new(runner));
        c.runner_args = vec!["-normal-priority".into()];
        c.ffmpeg = "no-ffmpeg-needed".into();
        c.have_encoder = Arc::new(|_| false);
        c.loopback_only = true;
    });
}

/// Points the archive crate at its worker program.
pub fn archive_worker() {
    wittyplay_archive::set_worker_program(wittyplay_testbins::program("wittyplay-archive", "wittyplay-archive-worker"));
}

/// A zip file holding one file.
pub fn write_zip(path: &std::path::Path, name: &str, body: &[u8]) {
    use std::io::Write;
    let f = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    z.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
    z.write_all(body).unwrap();
    z.finish().unwrap();
}

/// A zip file holding these files, each with a few bytes of its own.
pub fn write_zip_of(path: &std::path::Path, names: &[&str]) {
    use std::io::Write;
    let f = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    for name in names {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(name.as_bytes()).unwrap();
    }
    z.finish().unwrap();
}

/// Waits (at most ten seconds) for something to happen.
pub async fn wait_for(mut ok: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("it never happened");
}

pub fn who(id: i64, name: &str, kind: &str) -> Who {
    Who { id, name: name.into(), admin: id == 1, profile: kind.into(), ..Default::default() }
}

/// The server's profiles in the tests: an owner, two adults, two Kids profiles and a guest.
pub async fn crowd() -> (tempfile::TempDir, tempfile::TempDir, Arc<App>, HostClient, LiveHost, [Who; 6]) {
    let (data, server, app, host, live) = setup(vec![game(7, "snes", "/games/a.sfc"), game(12, "snes", "/games/b.sfc")]).await;
    let people = [
        who(1, "owner", "adult"),
        who(2, "alex", "adult"),
        who(3, "sam", "adult"),
        who(4, "kit", "kids"),
        who(5, "kira", "kids"),
        who(6, "gus", "guest"),
    ];
    *live.0.users.lock().unwrap() =
        people.iter().map(|p| User { id: p.id.to_string(), name: p.name.clone(), admin: p.admin, avatar: None }).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    for p in &people {
        app.play.profiles.set(p.id, &p.profile, if matches!(p.id, 2 | 3) { now } else { 0 });
    }
    (data, server, Arc::new(app), host, live, people)
}
