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

/// Sets a plan to start on one core (Go's `planOn`).
async fn plan_on(app: &App, host: &HostClient, p: &mut Plan, core: &Core, software: bool) {
    let os = host_goos();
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
        p.cpu_options = cpu_drawing_on(&core.id, os).unwrap_or_default();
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
    let software = p.software && cpu_options(core, host_goos()).is_some();
    plan_on(app, host, p, core, software).await;
    p.fallbacks.clear();
}

/// Reads the settings that say how games run into the manager, before a game starts (Go's `Configure`).
async fn configure(app: &App, host: &HostClient) -> Result<(), String> {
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
                if core_draws_on_gpu(&other) && (!no_gpu.is_empty() || !draws_wrong_here(&other, host_goos()).is_empty()) {
                    let Some(cpu) = cpu_options(&other, host_goos()) else { continue };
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
