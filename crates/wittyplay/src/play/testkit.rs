// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the tests of the play routes share: a server's host API as much as starting and playing games asks of it
//! (Go's `liveHost`): items with their files, the sessions it's told of, its accounts. Nothing here touches the
//! network or makes a sound.

use crate::app::App;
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
        let u = |id, name: &str, admin| User { id, name: name.into(), admin, avatar: None };
        Ok(Users { users: vec![u(1, "owner", true), u(3, "willow", false), u(4, "kit", false), u(9, "pat", false)] })
    }

    async fn items_allowed(&self, (): (), body: AllowedRequest) -> Result<Allowed, Problem> {
        let hidden = self.0.hidden.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Ok(Allowed { allowed: body.items.iter().map(|i| !hidden.contains(i)).collect() })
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
        title: format!("Game {id}"),
        files: vec![ItemFile { index: 0, name: path.rsplit('/').next().unwrap_or("").into(), path: path.into(), size: 1, mime: None }],
        fields: [("console".to_string(), console.into())].into(),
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
