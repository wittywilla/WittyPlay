// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which core plays a game (the parts of Go's api/decide.go the cores and consoles routes need:
//! `PreferredCores`, `PreferredCore`, `PickCore`, `gameCoreChoice` and `NoteCorePlay`; the rest of
//! that file, `PlanGame` and `CheckGame`, belongs to the play group).

use crate::app::App;
use crate::platforms::{
    DRAWS_NONE, SOFTWARE_NOTICE, all_offered_need_card, card_fault, card_fault_notice, cpu_drawing_on, draws_here, keeps_on_cpu,
};
use rusqlite::params;
use std::collections::BTreeMap;
use std::path::Path;
use witty::host::HostClient;
use wittyplay_core::bios::missing_bios;
use wittyplay_core::consoles::Console;
use wittyplay_core::traits::traits;
use wittyplay_cores::Core;

/// The setting that says which core each console plays on unless a game says otherwise: a JSON
/// object, console to core (the server's `gamingCores`).
pub const SETTING_CORES: &str = "gamingCores";

/// Which core each console plays on unless a game says otherwise.
pub fn preferred_cores(app: &App) -> BTreeMap<String, String> {
    app.config::<BTreeMap<String, String>>(SETTING_CORES).ok().flatten().unwrap_or_default()
}

/// The core an administrator chose for one game, or "".
pub fn game_core_choice(app: &App, item: i64) -> String {
    let Ok(db) = app.db() else { return String::new() };
    db.lock().query_row("SELECT core_id FROM game_core_choice WHERE item_id = ?", [item], |r| r.get(0)).unwrap_or_default()
}

/// A core a console's list names.
pub fn console_lists_core(c: &Console, id: &str) -> bool {
    c.cores.iter().any(|x| x.id == id)
}

/// Decides what to ask the cores for: this game's own choice, then the console's, then, when
/// nothing in the table is here, the first custom core assigned to the console. Only cores from the
/// table, or approved and assigned for this console, count, so no setting can reach a file nobody
/// approved. "" asks for the first core here.
pub fn preferred_core(app: &App, console: &Console, item: i64) -> String {
    let Ok(e) = app.engine() else { return String::new() };
    let all = e.cores.list();
    let usable = |id: &str| {
        all.iter().find(|c| c.id == id).is_some_and(|c| {
            !c.unapproved
                && (c.source != wittyplay_cores::SOURCE_CUSTOM || c.consoles.contains(&console.id) || console_lists_core(console, id))
        })
    };
    if item != 0 {
        let id = game_core_choice(app, item);
        if !id.is_empty() && usable(&id) {
            return id;
        }
    }
    if let Some(id) = preferred_cores(app).get(&console.id)
        && !id.is_empty()
        && usable(id)
    {
        return id.clone();
    }
    if e.cores.for_console(console, "").is_some() {
        return String::new();
    }
    all.iter()
        .find(|c| c.source == wittyplay_cores::SOURCE_CUSTOM && c.consoles.contains(&console.id))
        .map(|c| c.id.clone())
        .unwrap_or_default()
}

/// The core a game would start on, as pressing Play chooses it.
#[derive(Debug, Clone, Default)]
pub struct Pick {
    /// What it starts on, or none.
    pub core: Option<Core>,
    /// It draws on a graphics card, which this server hasn't got or draws it wrongly on, so the
    /// processor draws it.
    pub software: bool,
    /// With `software`: the speed caveat, and why.
    pub notice: String,
    /// With no core: the one wanted, which is missing a BIOS.
    pub blocked: Option<Core>,
    /// With no core: why what could play it can't draw on this server.
    pub no_gpu: String,
}

/// A core draws on a graphics card.
pub fn core_draws_on_gpu(c: &Core) -> bool {
    if c.source == wittyplay_cores::SOURCE_CUSTOM { c.wants_gpu } else { traits(&c.id).gpu }
}

/// Says a core draws wrongly on this system's graphics card, and why; "" when it doesn't. Never
/// for a custom core.
pub fn draws_wrong_here(c: &Core, host_os: &str) -> String {
    if c.source == wittyplay_cores::SOURCE_CUSTOM {
        return String::new();
    }
    card_fault(host_os, &c.id).unwrap_or_default().to_string()
}

/// The options that have a core drawn by the processor, or none if it can't be. Never for a
/// custom core: what it offers isn't known.
pub fn cpu_options(c: &Core, host_os: &str) -> Option<BTreeMap<String, String>> {
    if c.source == wittyplay_cores::SOURCE_CUSTOM {
        return None;
    }
    cpu_drawing_on(&c.id, host_os)
}

/// Says a core can't run at all without a graphics card.
pub fn needs_card(c: &Core, host_os: &str) -> bool {
    core_draws_on_gpu(c) && cpu_options(c, host_os).is_none()
}

/// The first of a console's cores, other than `first`, that draws on a graphics card and draws
/// right on this system's: what plays when nobody chose a core and `first` draws wrongly here.
pub fn right_on_the_card(list: &[Core], first: &Core, host_os: &str, draws_on_card: impl Fn(&Core) -> bool) -> Option<Core> {
    list.iter()
        .find(|c| {
            c.source != wittyplay_cores::SOURCE_CUSTOM && c.id != first.id && draws_wrong_here(c, host_os).is_empty() && draws_on_card(c)
        })
        .cloned()
}

/// Chooses a game's core (`item` 0 for a console's games in general). On a server without a
/// graphics card it can use, a core that draws on one starts with the processor drawing, if it
/// can; if not, it gives way to another installed core that needs no card, and then to one that can
/// do without. When none can play it here, `no_gpu` says why, ahead of a missing BIOS or core:
/// finding either would change nothing.
pub async fn pick_core(app: &App, host: &HostClient, console: &Console, item: i64) -> Pick {
    let Ok(e) = app.engine() else { return Pick::default() };
    let system = e.system.clone();
    let os = e.host_os.clone();
    // Goes through preferred_core: it's what keeps a file nobody approved from being used.
    let preferred = preferred_core(app, console, item);
    let (core, blocked) = e.cores.playable(console, &preferred, &system);
    if let Some(c) = &core
        && !core_draws_on_gpu(c)
    {
        return Pick { core, ..Pick::default() };
    }
    if core.is_none() && blocked.is_none() && !all_offered_need_card(console, &os) {
        return Pick::default(); // nothing installed, and a core that would play here could be
    }
    if core.is_none()
        && let Some(b) = &blocked
        && !needs_card(b, &os)
    {
        return Pick { blocked, ..Pick::default() };
    }
    let why = app.gpu_missing(host).await;
    if why.is_empty() {
        if let Some(c) = &core
            && !draws_wrong_here(c, &os).is_empty()
        {
            // Nobody chose it: a core that draws right on this system's card plays instead.
            if preferred.is_empty()
                && !keeps_on_cpu(&c.id)
                && let Some(other) = right_on_the_card(&e.cores.all_for_console(console, ""), c, &os, |x| {
                    core_draws_on_gpu(x) && missing_bios(&x.id, &system).is_empty()
                })
            {
                return Pick { core: Some(other), ..Pick::default() };
            }
            if cpu_options(c, &os).is_some() {
                return Pick { core, software: true, notice: card_fault_notice(&os), ..Pick::default() };
            }
        }
        return Pick { core, blocked, ..Pick::default() };
    }
    if let Some(c) = &core
        && cpu_options(c, &os).is_some()
    {
        return Pick { core, software: true, notice: SOFTWARE_NOTICE.to_string(), ..Pick::default() };
    }
    let mut needs_bios: Option<Core> = None;
    let mut on_cpu: Option<Core> = None;
    for c in e.cores.all_for_console(console, &preferred) {
        // A custom core only ever runs where an administrator chose it.
        if c.source == wittyplay_cores::SOURCE_CUSTOM {
            continue;
        }
        let bios = missing_bios(&c.id, &system).is_empty();
        if core_draws_on_gpu(&c) {
            if cpu_options(&c, &os).is_none() {
                continue;
            }
            if bios && on_cpu.is_none() {
                on_cpu = Some(c);
            } else if !bios && needs_bios.is_none() {
                needs_bios = Some(c); // it would play here, drawn by the processor, with a BIOS
            }
        } else if bios {
            return Pick { core: Some(c), ..Pick::default() };
        } else if needs_bios.is_none() {
            needs_bios = Some(c);
        }
    }
    if let Some(c) = on_cpu {
        return Pick { core: Some(c), software: true, notice: SOFTWARE_NOTICE.to_string(), ..Pick::default() };
    }
    if let Some(c) = needs_bios {
        return Pick { blocked: Some(c), ..Pick::default() }; // it would play here, with a BIOS
    }
    Pick { no_gpu: why, ..Pick::default() }
}

/// Adds to what's known about a core on a game. Every core is counted, the table's too: it's how
/// "works best" can mean something.
pub fn note_core_play(app: &App, core: &str, item: i64, starts: i64, failures: i64, seconds: f64, last_err: &str) {
    if core.is_empty() {
        return;
    }
    let last_err: String = last_err.chars().take(400).collect();
    let Ok(db) = app.db() else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let r = db.lock().execute(
        "INSERT INTO game_core_plays(core_id, item_id, starts, failures, seconds, last_error, last_at) VALUES(?,?,?,?,?,?,?)
         ON CONFLICT(core_id, item_id) DO UPDATE SET starts = starts + excluded.starts, failures = failures + excluded.failures, seconds = seconds + excluded.seconds,
         last_error = CASE WHEN excluded.last_error != '' THEN excluded.last_error ELSE last_error END, last_at = excluded.last_at",
        params![core, item, starts, failures, seconds, last_err, now],
    );
    if let Err(e) = r {
        tracing::warn!(cat = "games", err = %e, "recording how a core went");
    }
}

/// A console's missing BIOS file for a pick that is blocked, or "".
pub fn bios_missing_for(pick: &Pick, system: &Path) -> String {
    pick.blocked.as_ref().map(|b| missing_bios(&b.id, system)).unwrap_or_default()
}

/// The word draws "none" means a core can't play here.
pub fn cannot_draw(os: &str, id: &str, no_gpu: &str) -> bool {
    draws_here(id, traits(id).gpu, no_gpu, os).0 == DRAWS_NONE
}
