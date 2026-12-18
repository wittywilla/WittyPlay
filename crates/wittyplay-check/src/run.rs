// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A whole run: the consoles and cores to try, the games, the workers and the report.

use std::collections::HashSet;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use wittyplay_core::Console;
use wittyplay_cores::Manager;

use crate::check::{CoreRef, Job, check_game};
use crate::config::Config;
use crate::duration;
use crate::games::{file_exists, find_games, find_runner, outside_repo};
use crate::install::{Net, PlaceInto, install_all};
use crate::report::{open_report, write_summary};
use crate::result::*;
use crate::smoke::smoke_check;

/// Does what the command line asked.
pub(crate) fn run(c: &mut Config, args: &[String]) -> Result<(), String> {
    if c.console.is_empty() || c.cores_dir.as_os_str().is_empty() || c.out.as_os_str().is_empty() {
        eprint!("{}", crate::config::USAGE);
        return Err("-console, -cores-dir and -out are needed".into());
    }
    c.out = outside_repo(&c.out)?;
    c.cores_dir = std::path::absolute(&c.cores_dir).map_err(|e| e.to_string())?;
    if c.runner.is_empty() {
        c.runner = find_runner()?;
    }
    std::fs::create_dir_all(&c.out).map_err(|e| e.to_string())?;
    if c.system_dir.as_os_str().is_empty() {
        c.system_dir = c.out.join("system");
    }
    c.system_dir = std::path::absolute(&c.system_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&c.system_dir).map_err(|e| e.to_string())?;

    let consoles: Vec<Console> = if c.console == "all" {
        wittyplay_core::consoles::all().iter().filter(|cn| !cn.hidden).cloned().collect()
    } else {
        vec![wittyplay_core::by_id(&c.console).ok_or_else(|| format!("no console {:?}", c.console))?]
    };
    let mut mgr = Manager::new(&c.cores_dir);
    mgr.system = Some(c.system_dir.clone());
    mgr.extra = Some(Vec::new());
    if c.install {
        mgr.data = Some(c.cores_dir.join("downloads"));
        mgr.fetch = Some(std::sync::Arc::new(Net::new()));
        mgr.native = Some(std::sync::Arc::new(PlaceInto(c.cores_dir.clone())));
        install_all(&mgr, &consoles);
    }

    let mut games: Vec<String> = Vec::new();
    if !args.is_empty() {
        if c.console == "all" {
            return Err("a game list needs one console".into());
        }
        games = find_games(args, &consoles[0]).map_err(|e| e.to_string())?;
        if c.every > 1 {
            games = games.into_iter().step_by(c.every).collect();
        }
        if c.limit > 0 && games.len() > c.limit {
            games.truncate(c.limit);
        }
    }

    let (mut report, done) = open_report(c).map_err(|e| e.to_string())?;
    let mut all: Vec<CheckResult> = done.clone();
    let seen: HashSet<String> = done.iter().filter(|r| r.outcome != OUTCOME_TOO_SLOW).map(CheckResult::key).collect();

    let mut work: Vec<Job> = Vec::new();
    for cn in &consoles {
        let list = match cores_to_try(c, &mgr, cn) {
            Ok(l) => l,
            Err(e) => {
                println!("{}: {e}", cn.id);
                continue;
            }
        };
        if list.is_empty() && (c.smoke || c.install) {
            println!("{}: no cores are offered for this console", cn.id);
        }
        for core in list {
            if c.smoke {
                work.push(Job { console: cn.clone(), core, game: String::new(), index: 0, smoke: true });
                continue;
            }
            for (i, g) in games.iter().enumerate() {
                if seen.contains(&key_of(&core.id, g)) {
                    continue;
                }
                work.push(Job { console: cn.clone(), core: core.clone(), game: g.clone(), index: i + 1, smoke: false });
            }
        }
    }
    if work.is_empty() && done.is_empty() {
        if c.install {
            return Ok(());
        }
        return Err("nothing to do: give a folder of games, or -smoke".into());
    }

    // A hard limit on what runs at once, and one writer for the report.
    let began = Instant::now();
    let total = work.len();
    let mut n = 0usize;
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<CheckResult>();
    {
        let (cfg, work, next) = (&*c, &work, &next);
        std::thread::scope(|s| {
            for _ in 0..cfg.jobs.max(1).min(total.max(1)) {
                let tx = tx.clone();
                s.spawn(move || {
                    loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(j) = work.get(i) else { break };
                        if tx.send(safely(cfg, j)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);
            for r in rx {
                n += 1;
                if let Ok(line) = serde_json::to_string(&r) {
                    let _ = writeln!(report, "{line}");
                    let _ = report.sync_data();
                }
                println!(
                    "[{n}/{total}] {} {} #{} {}{}  {:.1}/{:.1} fps",
                    r.console,
                    r.core,
                    r.index,
                    r.outcome,
                    warn_text(&r),
                    r.fps,
                    r.target_fps
                );
                all.push(r);
            }
        });
    }
    println!("{n} checks in {}", duration::show(duration::round(began.elapsed(), Duration::from_secs(1))));
    write_summary(c, &all).map_err(|e| e.to_string())
}

/// Turns a panic in the tool itself into one bad result, so a run survives.
fn safely(c: &Config, j: &Job) -> CheckResult {
    catch_unwind(AssertUnwindSafe(|| if j.smoke { smoke_check(c, j) } else { check_game(c, j) })).unwrap_or_else(|p| {
        let why = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
        CheckResult {
            console: j.console.id.clone(),
            core: j.core.id.clone(),
            file: j.game.clone(),
            index: j.index,
            outcome: OUTCOME_TOOL_ERROR.into(),
            reason: why,
            ..CheckResult::default()
        }
    })
}

fn warn_text(r: &CheckResult) -> String {
    if r.warnings.is_empty() { String::new() } else { format!(" [{}]", r.warnings.join(",")) }
}

fn cores_to_try(c: &Config, mgr: &Manager, cn: &Console) -> Result<Vec<CoreRef>, String> {
    if c.core != "all" && !c.core.is_empty() {
        if c.core.contains(['/', '\\']) || file_exists(std::path::Path::new(&c.core)) {
            let abs: PathBuf = std::path::absolute(&c.core).map_err(|e| e.to_string())?;
            let stem = abs.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let id = stem.strip_suffix("_libretro").unwrap_or(&stem).to_string();
            return Ok(vec![CoreRef { id, path: abs.to_string_lossy().into_owned() }]);
        }
        let got = mgr.find(&c.core).ok_or_else(|| format!("core {} is not installed; use -install", c.core))?;
        return Ok(vec![CoreRef { id: got.id, path: got.path.to_string_lossy().into_owned() }]);
    }
    let mut out = Vec::new();
    for want in &cn.cores {
        match mgr.find(&want.id) {
            Some(got) => out.push(CoreRef { id: got.id, path: got.path.to_string_lossy().into_owned() }),
            None => println!("{}: core {} is not installed", cn.id, want.id),
        }
    }
    Ok(out)
}
