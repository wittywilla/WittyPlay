// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's page: will it play? What a game needs and whether this
//! server has it, said in time for its page to say so rather than the Play button finding out.

use crate::app::App;
use crate::bios::region_bios_for;
use crate::consoles::console_known;
use crate::custom::custom_for;
use crate::decide::{core_draws_on_gpu, pick_core};
use crate::gameitem::Game;
use crate::platforms::{console_runs_on, gpu_message, host_goarch, host_goos, installable_core, platform_words};
use crate::play::prepare::encrypted_message;
use crate::standalone::{ready_emulator, standalone_words};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::Path;
use witty::host::{HostClient, ReadItemFileParams};
use witty::web::HeaderMap;
use wittyplay_core::bios::{BIOS_FOLDER_NAME, bios_help, missing_bios};
use wittyplay_core::consoles::{Console, TEST_CONSOLE, by_id};
use wittyplay_core::threeds::inspect_3ds_start;
use wittyplay_core::traits::{BiosRule, start_options, traits};

/// One of a console's BIOS files, for a game's check.
#[derive(Debug, Clone, Default, Serialize)]
struct CheckBios {
    file: String,
    #[serde(rename = "for")]
    for_: String,
    required: bool,
    found: bool,
    /// The file a core that takes any name will start this game with.
    #[serde(skip_serializing_if = "String::is_empty")]
    using: String,
    /// Where the file was found, when it was found by its checksum.
    #[serde(skip_serializing_if = "String::is_empty")]
    from: String,
}

/// For a game, the BIOS file its core with a required BIOS would start with, by name within the rule's
/// folder.
fn bios_in_use(app: &App, console: &Console, game: &Game, system: &Path) -> Option<(&'static BiosRule, String)> {
    for c in &console.cores {
        let Some(rule) = traits(&c.id).required_bios else { continue };
        if rule.option.is_empty() || !missing_bios(&c.id, system).is_empty() {
            continue;
        }
        let current = start_options(&console.id, &c.id, "", system).get(rule.option).cloned().unwrap_or_default();
        return Some((rule, region_bios_for(app, game.library, &crate::beside::scan_path(app, game), rule.folder, &current)));
    }
    None
}

/// Writes `ready`, `reason` and `message` into the answer.
fn say(out: &mut Map<String, Value>, ready: bool, reason: &str, message: String) {
    out.insert("ready".into(), ready.into());
    out.insert("reason".into(), reason.into());
    out.insert("message".into(), message.into());
}

/// How much of a 3DS file says whether it is encrypted.
const HEAD_3DS: i64 = 64 << 10;

/// Whether a 3DS game is an encrypted copy, by the start of its file as the server reads it. A file that can't be
/// read says nothing here; starting the game looks at the whole of it.
async fn encrypted_3ds(host: &HostClient, game: &Game) -> bool {
    let id = game.id.to_string();
    let Ok(it) = host.get_item(&id, &Default::default()).await else { return false };
    let Some(f) = it.files.iter().find(|f| f.path == game.path() && f.size > 0) else { return false };
    let q = ReadItemFileParams { path: Some(f.path.clone()), range: Some(format!("bytes=0-{}", f.size.min(HEAD_3DS) - 1)) };
    let Ok(r) = host.read_item_file(&id, f.index, &q, HeaderMap::new()).await else { return false };
    let Ok(Some(head)) = crate::beside::body_of(r, HEAD_3DS as usize).await else { return false };
    inspect_3ds_start(head, f.size, wittyplay_core::paths::ext(&f.path)).is_ok_and(|i| i.encrypted)
}

/// Says what a game needs and whether this server has it: `GET /games/{id}/check`'s answer (`ready`, `reason`,
/// `message`, `bios`, `core`, `needsGpu`, `software`, `notice`, `runsOn`, `alternative`, `noBuild`, `emulator`,
/// `file`). A console this server doesn't know is `{"ready": false, "reason": "unknown", "bios": []}`.
pub async fn check_game(app: &App, host: &HostClient, game: &Game) -> Value {
    let console = by_id(&game.console).filter(|_| console_known(&game.console));
    let Some(console) = console else { return json!({"ready": false, "reason": "unknown", "bios": []}) };
    let Ok(eng) = app.engine() else { return json!({"ready": false, "reason": "unknown", "bios": []}) };
    let system = eng.system.clone();
    let records = app.bios_records();
    let mut bios = Vec::with_capacity(console.bios.len());
    for b in &console.bios {
        let mut e = CheckBios {
            file: b.file.clone(),
            for_: b.for_.clone(),
            required: b.required,
            found: system.join(&b.file).exists(),
            ..Default::default()
        };
        if e.found {
            e.from = records.get(&b.file).map(|r| r.from.clone()).unwrap_or_default();
        } else if b.required {
            // A core that takes any file its rule accepts, under any name: the one it would use.
            if let Some((rule, using)) = bios_in_use(app, &console, game, &system)
                && !using.is_empty()
            {
                e.found = true;
                e.from = records.get(&format!("{}/{using}", rule.folder)).map(|r| r.from.clone()).unwrap_or_default();
                e.using = using;
            }
        }
        bios.push(e);
    }
    let mut out = Map::new();
    out.insert("console".into(), console.id.clone().into());
    out.insert("consoleName".into(), console.name.clone().into());
    out.insert("bios".into(), serde_json::to_value(&bios).unwrap_or_default());
    out.insert("biosFolder".into(), BIOS_FOLDER_NAME.into());
    if console.id == TEST_CONSOLE {
        out.insert("ready".into(), true.into());
        return Value::Object(out);
    }
    if !console.unavailable.is_empty() && !custom_for(app, &console.id) {
        say(&mut out, false, "unavailable", console.unavailable.clone());
        return Value::Object(out);
    }
    // An encrypted copy can't play on any server, so that comes before what this one lacks, and says the same as
    // Play would.
    if console.id == "3ds" && encrypted_3ds(host, game).await {
        say(&mut out, false, "encrypted", encrypted_message());
        out.insert("encrypted".into(), true.into());
        return Value::Object(out);
    }
    let pick = pick_core(app, host, &console, game.id).await;
    if pick.core.is_none() {
        // No core plays it here: a standalone emulator may.
        let offers = eng.offers.console_offers(&eng.system).await.get(&console.id).cloned().unwrap_or_default();
        if let Some(e) = ready_emulator(&offers) {
            out.insert("ready".into(), true.into());
            out.insert("emulator".into(), json!({"id": e.id, "name": e.name, "version": e.version}));
            return Value::Object(out);
        }
        if console.cores.is_empty() {
            say(&mut out, false, "emulator", standalone_words(&console, &offers));
            return Value::Object(out);
        }
    }
    if let Some(core) = &pick.core {
        out.insert("ready".into(), true.into());
        out.insert("core".into(), json!({"id": core.id, "name": core.name, "license": core.license}));
        out.insert("needsGpu".into(), (!pick.software && core_draws_on_gpu(core)).into());
        if pick.software {
            // It plays, drawn by the processor: how it may run, before anyone presses Play.
            out.insert("software".into(), true.into());
            out.insert("notice".into(), pick.notice.clone().into());
        }
    } else if !pick.no_gpu.is_empty() {
        // Not on this server, and why: the Play button would only be turned away. Where it would play, for
        // whoever runs the server.
        say(&mut out, false, "gpu", gpu_message(&console.name, &pick.no_gpu));
        out.insert("needsGpu".into(), true.into());
        out.insert("gpuMissing".into(), pick.no_gpu.clone().into());
        out.insert("runsOn".into(), serde_json::to_value(console_runs_on(&console)).unwrap_or_default());
    } else if let Some(b) = &pick.blocked {
        say(&mut out, false, "bios", bios_help(&b.id, &console.name));
        out.insert("file".into(), missing_bios(&b.id, &system).into());
    } else {
        let none = format!("No core is installed for {}.", console.name);
        say(&mut out, false, "core", none.clone());
        out.insert("runsOn".into(), serde_json::to_value(console_runs_on(&console)).unwrap_or_default());
        // Only asked, once, if one of its cores needs a card.
        let why = if console.cores.iter().any(|c| traits(&c.id).gpu) { app.gpu_missing(host).await } else { String::new() };
        if let Some(alt) = installable_core(&console, &eng.host_os, || why.clone()) {
            out.insert("message".into(), format!("{none} {} would play it on this server.", alt.name).into());
            out.insert("alternative".into(), serde_json::to_value(&alt).unwrap_or_default());
        } else {
            // Not one of its cores is published for this platform: installing can't help here.
            out.insert("noBuild".into(), true.into());
            out.insert(
                "message".into(),
                format!(
                    "No core for {} is published for {}, so its games can't play on this server.",
                    console.name,
                    platform_words(host_goos(), host_goarch())
                )
                .into(),
            );
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::coretest::{Games, put_cores, set_card, test_app};
    use crate::testhost::serve;
    use wittyplay_stream::gpu::GpuProbe;

    const MAC_NO_GPU: &str =
        "this server has no usable graphics card for this game: hardware-rendered games run on Windows, Linux and macOS servers";

    /// A game whose file is in `dir`.
    fn game_in(dir: &std::path::Path, id: i64, console: &str, file: &str, bytes: &[u8]) -> Game {
        let p = dir.join(file);
        std::fs::write(&p, bytes).unwrap();
        Game { id, library: 1, console: console.into(), title: "Made Up Quest".into(), files: vec![file.into()] }
    }

    /// A processor-drawn game's answer, with a card and without.
    #[tokio::test]
    async fn the_processor_draws_where_a_core_can() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { error: MAC_NO_GPU.into(), ..Default::default() });
        put_cores(&app, &["mupen64plus_next"]);
        let g = game_in(d.path(), 7, "n64", "Game.z64", &[&[0x80, 0x37, 0x12, 0x40][..], &[0; 4092]].concat());
        let c = check_game(&app, &host, &g).await;
        assert_eq!((&c["ready"], &c["software"], &c["needsGpu"]), (&json!(true), &json!(true), &json!(false)), "check: {c}");
        assert!(c["notice"].as_str().is_some_and(|n| !n.is_empty()), "the notice: {c}");
        // With a card, it draws on the card, where the card draws it right.
        set_card(&app, GpuProbe { name: "A card".into(), ..Default::default() });
        let c = check_game(&app, &host, &g).await;
        assert_eq!((&c["ready"], c.get("software"), &c["needsGpu"]), (&json!(true), None, &json!(true)), "with a card: {c}");
    }

    /// A console whose every core needs a card, on a server without one, says so in the check.
    #[tokio::test]
    async fn a_gpu_game_says_not_on_this_server() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { error: MAC_NO_GPU.into(), ..Default::default() });
        put_cores(&app, &["flycast", "fceumm"]);
        let dc = game_in(d.path(), 7, "dc", "Game.gdi", b"1\n");
        let c = check_game(&app, &host, &dc).await;
        assert_eq!((&c["ready"], &c["reason"]), (&json!(false), &json!("gpu")), "check: {c}");
        assert!(c.get("runsOn").is_some(), "where it would play: {c}");
    }

    /// Play's other answers: a console nobody plays here, no core, a standalone-only console, a BIOS missing, then
    /// ready once it's beside the game.
    #[tokio::test]
    async fn the_check_says_what_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { name: "A card".into(), ..Default::default() });
        let unknown = game_in(d.path(), 6, "no-such-console", "Game.bin", b"x");
        let c = check_game(&app, &host, &unknown).await;
        assert_eq!((&c["ready"], &c["reason"]), (&json!(false), &json!("unknown")), "{c}");
        let nes = game_in(d.path(), 7, "nes", "Game.nes", b"NES\x1a");
        let c = check_game(&app, &host, &nes).await;
        assert_eq!((&c["ready"], &c["reason"]), (&json!(false), &json!("core")), "{c}");
        assert!(c["message"].as_str().unwrap().contains("No core is installed"), "{c}");
        put_cores(&app, &["pcsx2"]);
        let ps2 = game_in(d.path(), 8, "ps2", "Game.iso", &[0; 4096]);
        let c = check_game(&app, &host, &ps2).await;
        assert_eq!((&c["ready"], &c["reason"]), (&json!(false), &json!("bios")), "check with no BIOS: {c}");
        assert!(c["file"].as_str().is_some_and(|f| !f.is_empty()), "{c}");
        // A BIOS left in a folder beside the game, under a name its core takes.
        let bios = app.system_dir().unwrap().join("pcsx2/bios/SCPH-39001_USA.BIN");
        std::fs::create_dir_all(bios.parent().unwrap()).unwrap();
        std::fs::write(&bios, vec![0u8; 4 << 20]).unwrap();
        let c = check_game(&app, &host, &ps2).await;
        assert_eq!(c["ready"], json!(true), "with a BIOS beside it: {c}");
    }

    /// On a Mac whose runner can use the card, PlayStation 2 plays on Play!, on the card.
    #[tokio::test]
    async fn a_mac_card_plays_ps2_on_play() {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.options.host_os = Some("darwin".into());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { name: "Apple M3 Pro".into(), ..Default::default() });
        put_cores(&app, &["pcsx2", "play"]);
        let bios = app.system_dir().unwrap().join("pcsx2").join("bios").join("SCPH-39001_USA.BIN");
        std::fs::create_dir_all(bios.parent().unwrap()).unwrap();
        std::fs::write(&bios, vec![0u8; 4 << 20]).unwrap();
        let g = game_in(d.path(), 7, "ps2", "Game.iso", &[0; 4096]);
        let c = check_game(&app, &host, &g).await;
        assert_eq!(
            (&c["ready"], c.get("software"), &c["needsGpu"], &c["core"]["id"]),
            (&json!(true), None, &json!(true), &json!("play")),
            "check: {c}"
        );
    }
}
