// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What decides how a game starts on this machine: its console, whether that plays here at all, the BIOS files
//! beside it, which core, that core's options, the cores to try next, a person's own settings and what to write
//! down when it fails (Go's api/decide.go `PlanGame`, `PlanOnly`, `Configure`, `CoreStartFailed` and api/options.go
//! `applyGameSettings`). It is the [`Planner`] the routes that start a game ask for.

use crate::api::gaming::core_fixes_on;
use crate::api::options::{apply_person_settings, over_options};
use crate::app::App;
use crate::bios::region_bios_for;
use crate::custom::{audit_core, check_custom_core, custom_for};
use crate::decide::{core_draws_on_gpu, cpu_options, draws_wrong_here, note_core_play, pick_core};
use crate::encoders;
use crate::gameitem::Game;
use crate::platforms::{cpu_drawing_on, gpu_message, host_goos, plain_gpu_reason, software_args};
use crate::play::plan::{Boxed, Plan, Planner, Refusal, no_core_body};
use crate::standalone::standalone_words;
use crate::web::Who;
use serde_json::json;
use std::path::Path;
use witty::host::HostClient;
use wittyplay_core::consoles::{TEST_CONSOLE, by_id};
use wittyplay_cores::{Core, SOURCE_CUSTOM};
use wittyplay_stream::gpu::NO_GPU_TEXT;
use wittyplay_stream::{CoreChoice, Options};

/// The planner of this module: it knows the consoles, the cores and what a person set.
pub struct ConsolePlanner;

/// The answer to a request for a game that can't draw here, and why (Go's `GPURefusal`).
pub fn gpu_refusal(console: &str, name: &str, why: &str) -> Refusal {
    Refusal {
        status: 409,
        body: json!({"error": gpu_message(name, why), "reason": "gpu", "needsGpu": true, "gpuMissing": why, "console": console}),
    }
}

/// The answer when a game's runner said, starting it, that there's no graphics card it can use; `None` for any
/// other failure (Go's `StartRefusal`).
pub fn start_refusal(console: &str, name: &str, err: &str) -> Option<Refusal> {
    if !err.contains(NO_GPU_TEXT) {
        return None;
    }
    let marker = format!("this server has {NO_GPU_TEXT}");
    let why = err.find(&marker).map(|i| plain_gpu_reason(&err[i..])).unwrap_or_default();
    Some(gpu_refusal(console, name, &why))
}

/// The system this server's games run on, as the engine knows it (a test can say another).
fn host_os(app: &App) -> String {
    app.engine().map(|e| e.host_os.clone()).unwrap_or_else(|_| host_goos().to_string())
}

/// Sets a plan to start on one core (Go's `planOn`).
async fn plan_on(app: &App, host: &HostClient, p: &mut Plan, core: &Core, software: bool) {
    let os = host_os(app);
    p.core_path = core.path.to_string_lossy().into_owned();
    p.core_id = core.id.clone();
    p.software = software;
    p.custom_core = core.source == SOURCE_CUSTOM;
    p.gpu = !software && core_draws_on_gpu(core);
    let fixes = core_fixes_on(app, host).await;
    p.runner_args = wittyplay_core::traits::runner_args_with(&core.id, fixes).into_iter().map(String::from).collect();
    p.cpu_options = Default::default();
    if software {
        p.runner_args = software_args(&core.id, &p.runner_args);
        p.cpu_options = cpu_drawing_on(&core.id, &os).unwrap_or_default();
    }
    p.core_options = start_options(app, host, &p.console.id, &core.id).await;
    (p.core_assets, p.load_limit) = (String::new(), None);
    if p.custom_core {
        p.core_assets = core.assets.to_string_lossy().into_owned();
        p.load_limit = Some(wittyplay_stream::probe::PROBE_TIMEOUT);
    }
}

/// The options a core starts a console's games with here: WittyPlay's own for it, at the resolution an
/// administrator chose (Go's `StartOptions`).
async fn start_options(app: &App, host: &HostClient, console: &str, core: &str) -> std::collections::BTreeMap<String, String> {
    let setting = crate::api::performance::gaming_setting(app, host, "gamingResolution", "").await;
    let system = app.engine().map(|e| e.system.clone()).unwrap_or_default();
    wittyplay_core::traits::start_options(console, core, &crate::api::performance::resolution_for(&setting, console), &system)
}

/// Changes a plan to start on exactly this core, with nothing else to try: what a Satellaview game and a
/// libdragon one need, which no other core loads. It keeps the plan's software drawing, where the processor draws
/// (Go's `PlanOnly`).
async fn plan_only(app: &App, host: &HostClient, p: &mut Plan, core: &Core) {
    let software = p.software && cpu_options(core, &host_os(app)).is_some();
    plan_on(app, host, p, core, software).await;
    p.fallbacks.clear();
}

/// Reads the settings that say how games run into the manager, before a game starts (Go's `Configure`).
pub(crate) async fn configure(app: &App, host: &HostClient) -> Result<(), String> {
    let (runner, args) = app.runner(host).await;
    // A runner the manager was given already (by a test, or an earlier start) stands when none is found now.
    if runner.is_empty() && app.play.manager.config().runner.is_empty() {
        return Err("WittyPlay's game runner is missing from this install".into());
    }
    let ffmpeg = match host.list_tools().await {
        Ok(t) => t.tools.into_iter().find(|t| t.name == "ffmpeg").map(|t| t.path).unwrap_or_default(),
        Err(e) => {
            tracing::warn!(cat = "games", err = %e, "the server's tools couldn't be asked");
            String::new()
        }
    };
    let setting = |k: &'static str, d: &'static str| async move { crate::api::performance::gaming_setting(app, host, k, d).await };
    let max_sessions = setting("gamingMaxSessions", "2").await.parse::<usize>().unwrap_or(0);
    let max_gpu = setting("gamingMaxGpuSessions", "2").await.parse::<usize>().unwrap_or(0);
    let port = app.settings.text(host, "gamingUdpPort", "0").await.parse::<u16>().unwrap_or(0);
    let frames_on_card = app.settings.text(host, "gamingGpuFrames", "1").await != "0";
    // The two address lists are arrays in settings.json (a comma-separated text is read as well).
    let list = |key: &'static str| async move {
        let all = app.settings.values(host).await;
        let from = all.ok().and_then(|v| v.get(key).cloned());
        match from {
            Some(serde_json::Value::Array(a)) => {
                a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
            }
            Some(serde_json::Value::String(t)) => t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>(),
            _ => Vec::new(),
        }
    };
    let (public_ips, stun) = (list("gamingPublicIp").await, list("gamingStun").await);
    // What FFmpeg can encode with: asked once for each program, and told to nobody's face but the log's.
    let probed = if ffmpeg.is_empty() {
        None
    } else {
        let program = ffmpeg.clone();
        tokio::task::spawn_blocking(move || encoders::probe(&program)).await.ok()
    };
    let switched = {
        let setting = app.settings.text(host, "hwEncoders", encoders::HW_ENCODERS_AUTO).await;
        let found = probed.as_ref().map(|p| p.hardware.clone()).unwrap_or_default();
        encoders::switched_on(&setting, &found)
    };
    if let Some(p) = &probed {
        tracing::info!(
            cat = "games",
            hardware = %switched.1.join(","),
            switched_on = %switched.0.join(","),
            not_working = %switched.2.join("; "),
            software = %encoders::software_encoders(&p.have),
            "game encoders"
        );
    }
    app.play.manager.configure(|c| {
        if !runner.is_empty() {
            (c.runner, c.runner_args) = (runner, args);
        }
        if !ffmpeg.is_empty() {
            c.ffmpeg = ffmpeg;
        }
        (c.max_sessions, c.max_gpu) = (max_sessions, max_gpu);
        c.udp_ports = (port != 0).then_some((port, port));
        (c.frames_on_card, c.public_ips, c.stun) = (frames_on_card, public_ips, stun);
        if let Some(p) = probed {
            (c.hw_encoders, c.gpu_encoders) = (switched.0, switched.1);
            c.have_encoder = std::sync::Arc::new(move |n| p.have.contains(n));
        }
    });
    if wittyplay_stream::net::behind_bridge() && port == 0 {
        tracing::info!(
            cat = "games",
            "in a container on its own network, so games stream over the server's own port (WebSocket). For WebRTC, publish a UDP port and set the same number in Settings, Games"
        );
    }
    Ok(())
}

impl Planner for ConsolePlanner {
    fn plan<'a>(&'a self, app: &'a App, host: &'a HostClient, _who: &'a Who, game: &'a Game) -> Boxed<'a, Result<Plan, Refusal>> {
        Box::pin(async move {
            let Some(c) = by_id(&game.console) else { return Err(Refusal::say(404, "not found")) };
            if !c.unavailable.is_empty() && !custom_for(app, &c.id) {
                return Err(Refusal::say(409, c.unavailable.clone()));
            }
            let system_dir = app.system_dir().map_err(|_| Refusal::say(503, "WittyPlay's data folder isn't available"))?;
            let mut p = Plan {
                console: c.clone(),
                core_path: wittyplay_ipc::TEST_CORE.into(),
                core_id: "test".into(),
                system_dir,
                ..Plan::default()
            };
            if c.id == TEST_CONSOLE {
                return Ok(p);
            }
            // BIOS files left in a folder beside the games are fetched first, for every core that might use one.
            let path = Path::new(game.path());
            app.find_bios_near(path);
            for want in &c.cores {
                if let Err(e) = wittyplay_core::bios::collect_bios(&c, &want.id, path, &p.system_dir) {
                    // File names only, never what is in them.
                    tracing::warn!(cat = "games", console = %c.id, core = %want.id, err = %e, "copying a BIOS");
                }
            }
            let pick = pick_core(app, host, &c, game.id).await;
            if !pick.no_gpu.is_empty() {
                return Err(gpu_refusal(&c.id, &c.name, &pick.no_gpu));
            }
            let Some(core) = pick.core else {
                if let Some(b) = pick.blocked {
                    return Err(Refusal {
                        status: 409,
                        body: json!({"error": wittyplay_core::bios::bios_help(&b.id, &c.name), "needBios": true, "console": c.id,
                            "file": wittyplay_core::bios::missing_bios(&b.id, &p.system_dir)}),
                    });
                }
                tracing::warn!(cat = "games", console = %c.id, game = %game.title, "a game couldn't start: no core is installed for its console");
                let mut body = no_core_body(&c);
                if c.cores.is_empty() {
                    body["error"] = json!(standalone_words(&c, &[]));
                }
                return Err(Refusal { status: 409, body });
            };
            if core.source == SOURCE_CUSTOM
                && let Err(e) = check_custom_core(app, host, &core).await
            {
                return Err(Refusal::say(409, e));
            }
            plan_on(app, host, &mut p, &core, pick.software).await;
            if pick.software {
                p.notices.push(pick.notice.clone());
            }
            if let Some(rule) = wittyplay_core::traits::traits(&core.id).required_bios
                && !rule.option.is_empty()
            {
                let current = p.core_options.get(rule.option).cloned().unwrap_or_default();
                let bios = region_bios_for(app, game.library, game.path(), rule.folder, &current);
                if !bios.is_empty() {
                    p.core_options = over_options(&p.core_options, &[(rule.option.to_string(), bios)].into());
                }
            }
            // If the game won't load on this core, the others get their turn.
            let e = app.engine().map_err(|_| Refusal::say(503, "WittyPlay's data folder isn't available"))?;
            let others: Vec<Core> = e.cores.all_for_console(&c, &core.id).into_iter().skip(1).collect();
            let os = host_os(app);
            let no_gpu = if others.iter().any(core_draws_on_gpu) { app.gpu_missing(host).await } else { String::new() };
            let fixes = core_fixes_on(app, host).await;
            for other in others {
                // A custom core only ever runs where an administrator assigned it, and after its check.
                if other.source == SOURCE_CUSTOM || !wittyplay_core::bios::missing_bios(&other.id, &p.system_dir).is_empty() {
                    continue;
                }
                let args = wittyplay_core::traits::runner_args_with(&other.id, fixes).into_iter().map(String::from).collect();
                let mut next = CoreChoice {
                    core: other.path.to_string_lossy().into_owned(),
                    core_id: other.id.clone(),
                    runner_args: args,
                    gpu: wittyplay_core::traits::traits(&other.id).gpu,
                    options: start_options(app, host, &c.id, &other.id).await,
                };
                if core_draws_on_gpu(&other) && (!no_gpu.is_empty() || !draws_wrong_here(&other, &os).is_empty()) {
                    let Some(cpu) = cpu_options(&other, &os) else { continue };
                    next.options = over_options(&next.options, &cpu);
                    next.gpu = false;
                    next.runner_args = software_args(&other.id, &next.runner_args);
                }
                p.fallbacks.push(next);
            }
            Ok(p)
        })
    }

    fn configure<'a>(&'a self, app: &'a App, host: &'a HostClient) -> Boxed<'a, Result<(), String>> {
        Box::pin(configure(app, host))
    }

    fn adjust<'a>(&'a self, app: &'a App, host: &'a HostClient, plan: &'a mut Plan, rom: &'a Path) -> Boxed<'a, Result<(), Refusal>> {
        Box::pin(async move {
            let c = plan.console.clone();
            let Some(e) = app.engine().ok() else { return Ok(()) };
            let rom_text = rom.to_string_lossy();
            if c.id == "snes" && wittyplay_core::satellaview::is_satellaview(&rom_text) {
                // No other core will load one, so nothing else is tried.
                let core = e.cores.all_for_console(&c, wittyplay_core::satellaview::SATELLAVIEW_CORE);
                let problem = if !plan.system_dir.join(wittyplay_core::satellaview::SATELLAVIEW_BIOS).exists() {
                    format!(
                        "This is a Satellaview broadcast game, which needs the receiver's cartridge. Put a copy of yours named {} in a folder named {} beside your {} games, and it will be found when you play. BIOS files are never downloaded for you.",
                        wittyplay_core::satellaview::SATELLAVIEW_BIOS,
                        wittyplay_core::bios::BIOS_FOLDER_NAME,
                        c.name
                    )
                } else if core.first().is_none_or(|k| k.id != wittyplay_core::satellaview::SATELLAVIEW_CORE) {
                    "This is a Satellaview broadcast game, which only plays on Mesen-S. An admin can install that core in Settings, Consoles & cores.".to_string()
                } else {
                    String::new()
                };
                if !problem.is_empty() {
                    return Err(Refusal {
                        status: 409,
                        body: json!({"error": problem, "console": c.id, "file": wittyplay_core::satellaview::SATELLAVIEW_BIOS}),
                    });
                }
                plan_only(app, host, plan, &core[0]).await;
            }
            // A custom core only runs where an administrator put it, so it's left to them.
            if c.id == "n64" && !plan.custom_core && wittyplay_core::libdragon::is_libdragon(rom) {
                let core = e.cores.all_for_console(&c, wittyplay_core::libdragon::LIBDRAGON_CORE);
                if core.first().is_none_or(|k| k.id != wittyplay_core::libdragon::LIBDRAGON_CORE) {
                    return Err(Refusal {
                        status: 409,
                        body: json!({"error": wittyplay_core::libdragon::LIBDRAGON_NEEDS_CORE, "otherCore": true, "console": c.id}),
                    });
                }
                // It runs on the processor alone: WittyPlay gives it the settings for that.
                plan_only(app, host, plan, &core[0]).await;
            }
            Ok(())
        })
    }

    fn settings<'a>(
        &'a self,
        app: &'a std::sync::Arc<App>,
        host: &'a HostClient,
        who: &'a Who,
        game: &'a Game,
        opts: &'a mut Options,
        safe_mode: bool,
    ) -> Boxed<'a, ()> {
        Box::pin(apply_person_settings(app, host, who, game, opts, safe_mode))
    }

    fn start_failed<'a>(
        &'a self,
        app: &'a App,
        host: &'a HostClient,
        who: &'a Who,
        plan: &'a Plan,
        game: &'a Game,
        err: &'a str,
    ) -> Boxed<'a, Option<Refusal>> {
        Box::pin(async move {
            if plan.core_id == "test" || plan.core_id.is_empty() {
                return None;
            }
            note_core_play(app, &plan.core_id, game.id, 1, 1, 0.0, err);
            if plan.custom_core {
                audit_core(host, who, "use-failed", &plan.core_id, &format!("item {}: {err}", game.id)).await;
            }
            start_refusal(&plan.console.id, &plan.console.name, err)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::{SETTING_CORES, pick_core};
    use crate::engine::coretest::{Games, put_cores, set_card, test_app};
    use crate::platforms::card_fault_notice;
    use crate::testhost::serve;
    use std::collections::BTreeMap;
    use wittyplay_stream::gpu::GpuProbe;

    const MAC_NO_GPU: &str =
        "this server has no usable graphics card for this game: hardware-rendered games run on Windows, Linux and macOS servers";
    const LLVMPIPE_NO: &str = "this server has no usable graphics card for this game (OpenGL here is only llvmpipe)";

    /// A game whose file is in `dir`.
    fn game_in(dir: &Path, id: i64, console: &str, file: &str, bytes: &[u8]) -> Game {
        let p = dir.join(file);
        std::fs::write(&p, bytes).unwrap();
        Game { id, library: 1, console: console.into(), title: "Made Up Quest".into(), files: vec![p.to_string_lossy().into_owned()] }
    }

    async fn plan_game(app: &App, host: &HostClient, g: &Game) -> Result<Plan, Refusal> {
        ConsolePlanner.plan(app, host, &Who::default(), g).await
    }

    /// A Nintendo 64 game on a server with no card it can use plays, drawn by the processor, with the options that
    /// have it do so over anything anyone chose, and no room made for a graphics driver. With a card, it draws on
    /// the card (Go TestTheProcessorDrawsWhereACoreCan, the plan parts).
    #[tokio::test]
    async fn the_processor_draws_where_a_core_can() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { error: MAC_NO_GPU.into(), ..Default::default() });
        put_cores(&app, &["mupen64plus_next"]);
        let g = game_in(d.path(), 7, "n64", "Game.z64", &[&[0x80, 0x37, 0x12, 0x40][..], &[0; 4092]].concat());
        let p = plan_game(&app, &host, &g).await.unwrap_or_else(|r| panic!("plan: {r:?}"));
        assert_eq!(p.core_id, "mupen64plus_next");
        assert!(p.software && !p.gpu, "plan: {p:?}");
        assert!(!p.runner_args.iter().any(|a| a == "-gpu"), "{:?}", p.runner_args);
        assert_eq!(p.notices.len(), 1);
        let drawing = crate::platforms::cpu_drawing_on("mupen64plus_next", "linux").unwrap();
        assert!(!drawing.is_empty());
        for (k, v) in &drawing {
            assert_eq!(p.cpu_options.get(k), Some(v), "{k}");
        }
        // With a card, it draws on the card, where the card draws it right.
        set_card(&app, GpuProbe { name: "A card".into(), ..Default::default() });
        let p = plan_game(&app, &host, &g).await.unwrap();
        assert!(!p.software && p.gpu && p.cpu_options.is_empty(), "with a card: {p:?}");
    }

    /// A console with a core of each kind plays on the one that needs no card, even where someone chose the other;
    /// with a card, the one chosen (Go TestSoftwareCoreStandsInForAGPUCore).
    #[tokio::test]
    async fn a_software_core_stands_in_for_a_gpu_core() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { error: LLVMPIPE_NO.into(), ..Default::default() });
        put_cores(&app, &["swanstation", "pcsx_rearmed"]);
        app.set_config(SETTING_CORES, Some(&BTreeMap::from([("ps1".to_string(), "swanstation".to_string())]))).unwrap();
        let ps1 = by_id("ps1").unwrap();
        let p = pick_core(&app, &host, &ps1, 7).await;
        assert_eq!(p.core.as_ref().map(|c| c.id.as_str()), Some("pcsx_rearmed"), "without a card: {p:?}");
        assert!(!p.software);
        set_card(&app, GpuProbe { name: "A card".into(), ..Default::default() });
        let p = pick_core(&app, &host, &ps1, 7).await;
        assert_eq!(p.core.as_ref().map(|c| c.id.as_str()), Some("swanstation"), "with a card: {p:?}");
    }

    /// A console whose every core needs a card, on a server without one, isn't played here, and says so: Play is
    /// turned away before a runner starts; a runner that says it can't find a card gets the same answer (Go
    /// TestAGPUGameSaysNotOnThisServerEverywhere, the plan parts).
    #[tokio::test]
    async fn a_gpu_game_is_turned_away_before_a_runner_starts() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { error: MAC_NO_GPU.into(), ..Default::default() });
        put_cores(&app, &["flycast", "fceumm"]);
        let dc = game_in(d.path(), 7, "dc", "Game.gdi", b"1\n");
        let no = plan_game(&app, &host, &dc).await.unwrap_err();
        assert_eq!(no.status, 409, "{no:?}");
        assert_eq!((&no.body["reason"], &no.body["needsGpu"]), (&json!("gpu"), &json!(true)), "{no:?}");
        // Other consoles still play.
        let nes = game_in(d.path(), 8, "nes", "Game.nes", b"NES\x1a");
        let p = plan_game(&app, &host, &nes).await.unwrap();
        assert!(p.core_id == "fceumm" && !p.gpu, "nes: {p:?}");
        // A runner that says, starting it, there's no card: the same answer.
        let dc = by_id("dc").unwrap();
        let err = "the game could not start: this server has no usable graphics card for this game (OpenGL here is only llvmpipe)";
        let no = start_refusal(&dc.id, &dc.name, err).expect("a missing card");
        assert_eq!(no.body["gpuMissing"], "OpenGL here is only llvmpipe", "{no:?}");
        assert!(start_refusal(&dc.id, &dc.name, "the core crashed").is_none(), "a crash isn't a missing card");
    }

    /// Play's other refusals: a console nobody plays here, no core, a console only an emulator program plays, a BIOS
    /// missing, then the BIOS found beside the game, and the test console, which needs no core (Go TestPlayRefusals,
    /// the plan parts).
    #[tokio::test]
    async fn play_refusals() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { name: "A card".into(), ..Default::default() });
        let unknown = game_in(d.path(), 6, "no-such-console", "Game.bin", b"x");
        assert_eq!(plan_game(&app, &host, &unknown).await.unwrap_err().status, 404);
        let nes = game_in(d.path(), 7, "nes", "Game.nes", b"NES\x1a");
        let no = plan_game(&app, &host, &nes).await.unwrap_err();
        assert_eq!((no.status, &no.body["needCore"]), (409, &json!(true)), "{no:?}");
        assert!(no.body["error"].as_str().unwrap().contains("No core is installed"), "{no:?}");
        // A console only a standalone emulator plays has no core to install, and says what it needs.
        let wiiu = game_in(d.path(), 8, "wiiu", "Game.rpx", &[0x7f, b'E', b'L', b'F']);
        let no = plan_game(&app, &host, &wiiu).await.unwrap_err();
        assert_eq!((no.status, no.body.get("needCore"), &no.body["needEmulator"]), (409, None, &json!(true)), "{no:?}");
        assert!(no.body["error"].as_str().unwrap().contains("standalone emulator"), "{no:?}");
        put_cores(&app, &["pcsx2"]);
        let ps2 = game_in(d.path(), 9, "ps2", "Game.iso", &[0; 4096]);
        let no = plan_game(&app, &host, &ps2).await.unwrap_err();
        assert_eq!(no.body["needBios"], json!(true), "{no:?}");
        assert!(no.body["file"].as_str().is_some_and(|f| !f.is_empty()), "{no:?}");
        // A BIOS left in a folder beside the game, under a name its core takes, is found when it's played.
        let bios = d.path().join(wittyplay_core::bios::BIOS_FOLDER_NAME).join("SCPH-39001_USA.BIN");
        std::fs::create_dir_all(bios.parent().unwrap()).unwrap();
        std::fs::write(&bios, vec![0u8; 4 << 20]).unwrap();
        let p = plan_game(&app, &host, &ps2).await.unwrap_or_else(|r| panic!("with a BIOS beside it: {r:?}"));
        assert_eq!(p.core_id, "pcsx2");
        let rule = wittyplay_core::traits::traits("pcsx2").required_bios.expect("PS2 needs a BIOS");
        assert!(p.core_options.get(rule.option).is_some_and(|v| !v.is_empty()), "the BIOS it starts with: {:?}", p.core_options);
        // The test console needs no core.
        let test = game_in(d.path(), 10, TEST_CONSOLE, "Game.wittytest", b"x");
        let p = plan_game(&app, &host, &test).await.unwrap();
        assert_eq!((p.core_path.as_str(), p.core_id.as_str()), (wittyplay_ipc::TEST_CORE, "test"));
    }

    /// A Satellaview game starts on Mesen-S alone, with the receiver's BIOS: without the file, or without
    /// that core, Play says which is missing.
    #[tokio::test]
    async fn a_satellaview_game_starts_on_the_accurate_core_with_its_bios() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        put_cores(&app, &["mednafen_supafaust"]);
        let game = game_in(d.path(), 7, "snes", "Broadcast.bs", &[1; 1024]);
        let rom = Path::new(game.path()).to_path_buf();
        let adjust = async |p: &mut Plan| ConsolePlanner.adjust(&app, &host, p, &rom).await;

        let mut p = plan_game(&app, &host, &game).await.unwrap();
        let no = adjust(&mut p).await.unwrap_err();
        assert_eq!((no.status, &no.body["file"]), (409, &json!("BS-X.bin")), "{no:?}");
        assert!(no.body["error"].as_str().unwrap().contains("named BS-X.bin in a folder named BIOS"), "{no:?}");

        let bios = d.path().join(wittyplay_core::bios::BIOS_FOLDER_NAME).join("BS-X.bin");
        std::fs::create_dir_all(bios.parent().unwrap()).unwrap();
        std::fs::write(&bios, vec![0u8; 1 << 20]).unwrap();
        let mut p = plan_game(&app, &host, &game).await.unwrap();
        let no = adjust(&mut p).await.unwrap_err();
        assert!(no.body["error"].as_str().unwrap().contains("only plays on Mesen-S"), "{no:?}");

        put_cores(&app, &["mednafen_supafaust", "mesen-s"]);
        let mut p = plan_game(&app, &host, &game).await.unwrap();
        adjust(&mut p).await.unwrap_or_else(|r| panic!("{r:?}"));
        assert_eq!(p.core_id, "mesen-s", "{p:?}");
        assert!(p.fallbacks.is_empty() && p.system_dir.join("BS-X.bin").exists(), "{p:?}");
    }

    /// The other cores are tried in turn when a game won't load: those with what they need, drawn by the processor
    /// where the card can't, and never a custom core (Go TestTheOtherCoresAreFallbacks).
    #[tokio::test]
    async fn the_other_cores_are_fallbacks() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { name: "A card".into(), ..Default::default() });
        put_cores(&app, &["fceumm", "nestopia", "mesen"]);
        let nes = game_in(d.path(), 7, "nes", "Game.nes", b"NES\x1a");
        let mut p = plan_game(&app, &host, &nes).await.unwrap();
        assert!(p.core_id == "fceumm" && p.fallbacks.len() == 2 && p.fallbacks[0].core_id != "fceumm", "{p:?}");
        // Only one core, for a game no other core loads.
        let mesen = app.engine().unwrap().cores.list().into_iter().find(|c| c.id == "mesen").unwrap();
        plan_only(&app, &host, &mut p, &mesen).await;
        assert!(p.core_id == "mesen" && p.fallbacks.is_empty(), "only: {p:?}");
    }

    /// On a Mac whose runner can use the card, PlayStation 2 plays on Play!, on the card, where nobody chose a core;
    /// someone who chose LRPS2 keeps it, drawn by the processor (Go TestAMacCardPlaysPS2OnPlay, the pick).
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
        let ps2 = by_id("ps2").unwrap();
        let p = pick_core(&app, &host, &ps2, 7).await;
        assert_eq!((p.core.as_ref().map(|c| c.id.as_str()), p.software), (Some("play"), false), "nobody chose: {p:?}");
        app.set_config(SETTING_CORES, Some(&BTreeMap::from([("ps2".to_string(), "pcsx2".to_string())]))).unwrap();
        let p = pick_core(&app, &host, &ps2, 7).await;
        assert_eq!(p.core.as_ref().map(|c| c.id.as_str()), Some("pcsx2"), "chosen: {p:?}");
        assert!(p.software && p.notice == card_fault_notice("darwin"), "{p:?}");
    }

    /// On a Mac with a card, 3DS plays on Azahar, drawn by the processor, rather than giving way to Panda3DS;
    /// someone who chose Panda3DS keeps it; elsewhere Azahar draws on the card (Go TestAMacPlays3DSOnAzaharsProcessor).
    #[tokio::test]
    async fn a_mac_plays_3ds_on_azahars_processor() {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.options.host_os = Some("darwin".into());
        let (_s, host) = serve(Games::of(vec![])).await;
        set_card(&app, GpuProbe { name: "Apple M3 Pro".into(), ..Default::default() });
        put_cores(&app, &["azahar", "panda3ds"]);
        let c = by_id("3ds").unwrap();
        let p = pick_core(&app, &host, &c, 0).await;
        assert_eq!(p.core.as_ref().map(|c| c.id.as_str()), Some("azahar"), "{p:?}");
        assert!(p.software && p.notice == card_fault_notice("darwin"), "{p:?}");
        app.set_config(SETTING_CORES, Some(&BTreeMap::from([("3ds".to_string(), "panda3ds".to_string())]))).unwrap();
        let p = pick_core(&app, &host, &c, 0).await;
        assert_eq!((p.core.as_ref().map(|c| c.id.as_str()), p.software), (Some("panda3ds"), false), "chosen: {p:?}");
        // On Linux, with nothing chosen, Azahar draws on the card.
        let mut linux = test_app(d.path());
        linux.options.host_os = Some("linux".into());
        set_card(&linux, GpuProbe { name: "Apple M3 Pro".into(), ..Default::default() });
        linux.set_config::<()>(SETTING_CORES, None).unwrap();
        let p = pick_core(&linux, &host, &c, 0).await;
        assert_eq!((p.core.as_ref().map(|c| c.id.as_str()), p.software), (Some("azahar"), false), "on Linux: {p:?}");
    }

    /// How each core went is counted, across games and for each (Go TestHowPlayWentIsCounted).
    #[tokio::test]
    async fn how_play_went_is_counted() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        note_core_play(&app, "fceumm", 7, 1, 0, 0.0, "");
        note_core_play(&app, "fceumm", 7, 0, 1, 30.0, "it stopped");
        note_core_play(&app, "", 7, 1, 0, 0.0, "");
        let db = app.db().unwrap();
        let (starts, failures, seconds, last): (i64, i64, f64, String) = db
            .lock()
            .query_row(
                "SELECT starts, failures, seconds, last_error FROM game_core_plays WHERE core_id = 'fceumm' AND item_id = 7",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((starts, failures, seconds, last.as_str()), (1, 1, 30.0, "it stopped"));
        let rows: i64 = db.lock().query_row("SELECT COUNT(*) FROM game_core_plays", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1, "a play with no core is not counted");
    }
}
