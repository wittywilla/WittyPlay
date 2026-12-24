// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The one switch for looking games up online: every request for details or pictures goes through
//! [`asking`], which sends nothing while it is off.

use crate::web::Fail;
use std::sync::Arc;
use wittyplay_meta::Ctx;
use wittyplay_meta::http::{Http, Request, Response};
use wittyplay_store::Db;

pub const CFG_ONLINE: &str = "onlineLookups";

/// On unless an administrator turned it off; off too when the choice can't be read.
pub fn online_on(db: &Db) -> bool {
    use rusqlite::OptionalExtension;
    let kept = db.lock().query_row("SELECT value FROM wittyplay_config WHERE key = ?", [CFG_ONLINE], |r| r.get::<_, String>(0)).optional();
    matches!(kept, Ok(v) if v.as_deref() != Some("false"))
}

/// Keeps the choice.
pub fn set_online(app: &crate::app::App, on: bool) -> Result<(), Fail> {
    app.set_config(CFG_ONLINE, Some(&on))?;
    if on && let Some(w) = app.worker() {
        w.kick();
    }
    Ok(())
}

struct Asking {
    db: Arc<Db>,
    inner: Arc<dyn Http>,
}

impl Http for Asking {
    fn send(&self, ctx: &Ctx, req: &Request, max_body: usize) -> Result<Response, String> {
        if !online_on(&self.db) {
            return Err("looking things up online is turned off".into());
        }
        self.inner.send(ctx, req, max_body)
    }
}

/// A network that sends nothing, for when the choice can't be read at all.
pub fn nobody() -> Arc<dyn Http> {
    struct Nobody;
    impl Http for Nobody {
        fn send(&self, _: &Ctx, _: &Request, _: usize) -> Result<Response, String> {
            Err("looking things up online is turned off".into())
        }
    }
    Arc::new(Nobody)
}

/// `inner`, behind the switch.
pub fn asking(db: Arc<Db>, inner: Arc<dyn Http>) -> Arc<dyn Http> {
    Arc::new(Asking { db, inner })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wittyplay_meta::http::mock::MockHttp;

    #[test]
    fn nothing_is_sent_while_it_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let app = crate::app::App::new(Some(dir.path().to_path_buf()));
        let net = Arc::new(MockHttp::new(|_| Response::new(200, "x")));
        let http = asking(app.db().unwrap(), net.clone());
        set_online(&app, false).unwrap();
        assert!(http.send(&Ctx::background(), &Request::get("https://example.org/"), 10).is_err());
        assert_eq!(net.count(), 0);
        set_online(&app, true).unwrap();
        assert!(http.send(&Ctx::background(), &Request::get("https://example.org/"), 10).is_ok());
        assert_eq!(net.count(), 1);
    }
}
