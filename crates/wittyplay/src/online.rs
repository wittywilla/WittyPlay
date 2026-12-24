// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The one switch for looking games up online: every request for details or pictures goes through
//! [`asking`], which sends nothing while it is off.

use crate::web::{Done, Fail, Who, body};
use serde_json::json;
use std::sync::Arc;
use wittyplay_meta::Ctx;
use wittyplay_meta::http::{Http, Request, Response};
use wittyplay_store::Db;

pub const CFG_ONLINE: &str = "onlineLookups";

/// What a person is told who asks for something that needs it while it is off.
pub const OFF: &str =
    "Looking games up online is off, so nothing was sent. Turn on \"Look up pictures and details online\" in WittyPlay's Settings first.";

/// The choice somebody made, if anybody has. The error: it can't be read.
fn chosen(db: &Db) -> rusqlite::Result<Option<bool>> {
    use rusqlite::OptionalExtension;
    let kept =
        db.lock().query_row("SELECT value FROM wittyplay_config WHERE key = ?", [CFG_ONLINE], |r| r.get::<_, String>(0)).optional()?;
    Ok(kept.map(|v| v != "false"))
}

/// Whether somebody has made that choice.
pub fn is_chosen(db: &Db) -> bool {
    matches!(chosen(db), Ok(Some(_)))
}

/// On unless somebody turned it off; off too when the choice can't be read.
pub fn online_on(db: &Db) -> bool {
    chosen(db).is_ok_and(|c| c.unwrap_or(true))
}

/// Refuses what a person asked for by hand that needs it, in words that say where to turn it on.
pub fn needs_online(app: &crate::app::App) -> Result<(), Fail> {
    if online_on(&*app.db()?) { Ok(()) } else { Err(Fail::new(409, "PLAY409", OFF)) }
}

/// GET /gamemeta/online: whether it is on, and whether anybody has chosen yet. The app that runs WittyPlay with no server
/// starts it off, and so asks.
pub fn do_online(app: &crate::app::App, who: &Who) -> Done {
    who.admin_only()?;
    let c = chosen(&*app.db()?).map_err(|e| Fail::failed("the choice can't be read", e))?;
    Ok((200, json!({"on": c.unwrap_or(true), "chosen": c.is_some()})))
}

/// PUT /gamemeta/online {on}: turns it on or off.
pub fn do_put_online(app: &crate::app::App, who: &Who, raw: &[u8]) -> Done {
    #[derive(serde::Deserialize)]
    struct Put {
        on: bool,
    }
    who.admin_only()?;
    let b: Put = body(raw, 1 << 10)?;
    set_online(app, b.on)?;
    do_online(app, who)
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
            return Err(OFF.into());
        }
        self.inner.send(ctx, req, max_body)
    }
}

/// A network that sends nothing, for when the choice can't be read at all.
pub fn nobody() -> Arc<dyn Http> {
    struct Nobody;
    impl Http for Nobody {
        fn send(&self, _: &Ctx, _: &Request, _: usize) -> Result<Response, String> {
            Err(OFF.into())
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

    #[test]
    fn it_is_on_until_somebody_chooses_and_only_an_administrator_does() {
        let dir = tempfile::tempdir().unwrap();
        let app = crate::app::App::new(Some(dir.path().to_path_buf()));
        let admin = Who { id: 1, admin: true, ..Default::default() };
        assert_eq!(do_online(&app, &admin).unwrap().1, json!({"on": true, "chosen": false}));
        assert_eq!(do_put_online(&app, &Who { id: 2, ..Default::default() }, br#"{"on":false}"#).unwrap_err().status, 403);
        assert_eq!(do_put_online(&app, &admin, br#"{"on":false}"#).unwrap().1, json!({"on": false, "chosen": true}));
        let no = needs_online(&app).unwrap_err();
        assert!(no.status == 409 && no.message.contains("Look up pictures and details online"), "{}", no.message);
        do_put_online(&app, &admin, br#"{"on":true}"#).unwrap();
        needs_online(&app).unwrap();
    }
}
