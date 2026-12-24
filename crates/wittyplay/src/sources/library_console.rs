// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittyplay.libraryConsoles`: one row for each games library, choosing the console its games are for.

use super::{Ctx, Row, cmd, item};
use crate::api::library::console_choice::console_of;
use crate::web::Fail;
use serde_json::{Value, json};
use wittyplay_core::consoles::{AUTO, all};

/// The rows, for an administrator alone.
pub async fn rows(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    if !c.who.admin {
        return Ok(vec![]);
    }
    let libs = crate::api::listing::games_libraries(c.host).await?;
    let mut options = vec![json!({"value": AUTO, "label": "Work it out from each file"})];
    let mut consoles: Vec<(String, Value)> = all()
        .iter()
        .filter(|k| !k.hidden)
        .map(|k| {
            let shown = crate::consoles::shown_console(c.app, k.clone());
            (shown.name.to_lowercase(), json!({"value": shown.id, "label": shown.name}))
        })
        .collect();
    consoles.sort_by(|a, b| a.0.cmp(&b.0));
    options.extend(consoles.into_iter().map(|c| c.1));
    Ok(libs
        .into_iter()
        .filter_map(|l| {
            let id = l.id.parse::<i64>().ok()?;
            let control = json!({"type": "select", "name": "console", "value": console_of(c.app, id), "options": options});
            Some(
                item(format!("library-console-{id}"), "view", &l.name)
                    .icon("folder")
                    .sub("Console. Choose one if this library holds only its games.")
                    .control(control)
                    .action(cmd("wittyplay:library.console", &l.id))
                    .done(),
            )
        })
        .collect())
}
