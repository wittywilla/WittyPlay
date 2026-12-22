// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the routes that start and join games share: who is asking, who may only look, and where the routes are.
//! A game itself is `gameitem::Game`.

use crate::web::{Fail, Who};

/// The console a game of someone's own PC is for (the server's `library.RigConsole`); it plays on that PC.
pub const RIG_CONSOLE: &str = "rig";

/// A guest can look, and bring nothing (the server's `canReact`). A Kids profile may bring its own saves.
pub fn only_looks(who: &Who) -> bool {
    !who.admin && who.profile == "guest"
}

/// Who is asking, noting what kind of profile they are for the friends lists (see [`super::profiles`]).
pub fn caller(app: &crate::app::App, cx: &witty::Cx) -> Result<Who, Fail> {
    let who = Who::of(app, cx)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    app.play.profiles.note(&who, now);
    Ok(who)
}

/// Where a client reaches this module's routes under the server (module API 7).
pub const ROUTE_BASE: &str = "/api/v2/modules/wittyplay";
