// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `POST /setup/games`: the end of the first-run step (Go's api/setup.go).

use super::AppState;
use crate::app::App;
use crate::web::{Done, Fail, Who, done};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use witty::web::{Response, Router, State, post};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/setup/games", post(setup_games))
}

/// POST /setup/games {skip}: only an administrator ends it. In Go the module then told the old
/// host that the step had ended (`POST /setup/games` to the host). Module API 7 has no call for
/// that: the host ends a step itself when the page it showed (`wittyplay-setup`) is left, so the
/// module only answers (see the gaps in docs/port/wittyplay.md).
pub fn do_setup(app: &App, who: &Who, body: &[u8]) -> Done {
    if !who.admin {
        return Err(Fail::new(403, "PLAY403", "Only an administrator sets up WittyPlay."));
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct In {
        skip: bool,
    }
    let cut = &body[..body.len().min(1 << 10)];
    let skip = if cut.iter().all(u8::is_ascii_whitespace) {
        false
    } else {
        serde_json::Deserializer::from_slice(cut)
            .into_iter::<In>()
            .next()
            .and_then(Result::ok)
            .ok_or_else(|| Fail::bad("A step's end is {skip}."))?
            .skip
    };
    // What the old host kept: the step is over, which the setup page (`wittyplay.setup`) says.
    app.set_config("setupDone", Some(&true))?;
    Ok((200, json!({"ok": true, "skipped": skip})))
}

async fn setup_games(State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Problem> {
    Ok(done(do_setup(&app, &Who::of(&cx)?, &body)))
}
