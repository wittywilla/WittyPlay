// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay.consoles`: every console, ready ones first, as tiles that open Settings' page of what
//! this server plays (Go's rpc/sdui.go `ConsoleItems`).

use super::{Ctx, item, page};
use crate::web::Fail;
use witty::module::SourceAnswer;

/// The row on the Games page goes when an administrator turns `showConsoles` off; a profile can ask
/// for only the consoles that play here, and `onlyPlayable` (its own choice) says so for all of its
/// lists.
pub async fn answer(c: &Ctx<'_>) -> Result<SourceAnswer, Fail> {
    let settings = c.host.get_settings().await.ok();
    let flag = |key: &str, def: bool, person: bool| {
        let from = settings.as_ref().map(|s| if person { &s.person } else { &s.values });
        from.and_then(|m| m.get(key)).and_then(serde_json::Value::as_bool).unwrap_or(def)
    };
    let mut only = c.ask.str("only");
    if only == "ready" && !flag("showConsoles", true, false) {
        return Ok(SourceAnswer::default());
    }
    if flag("onlyPlayable", false, true) {
        only = "ready".into();
    }
    let offers = match c.app.engine() {
        Ok(e) => e.offers.console_offers(&e.system).await,
        Err(_) => Default::default(),
    };
    let (mut ready, mut rest) = (vec![], vec![]);
    for k in wittyplay_core::consoles::all().iter() {
        if k.hidden {
            continue;
        }
        let (ok, how) = crate::consoles::console_standing(c.app, k, offers.get(&k.id).map_or(&[], Vec::as_slice));
        let it = item(&k.id, "view", &k.name).sub(how).icon("game").route("/settings/games-support");
        if ok {
            ready.push(it.done());
        } else if only != "ready" {
            rest.push(it.badges(["Not yet"]).done());
        }
    }
    ready.append(&mut rest);
    Ok(page(ready, c.ask.offset, c.ask.limit))
}
