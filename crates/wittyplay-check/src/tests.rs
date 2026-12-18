// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Go tool's five tests, and what the port added: the report's field names, the command line,
//! and the tool run end to end on the fake core in the real runner.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use wittyplay_core::by_id;
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;

use crate::check::{CoreRef, Job, check_game};
use crate::config::{Config, Parsed};
use crate::games::{find_games, outside_repo};
use crate::proc::{best_match, screen_colors};
use crate::result::*;
use crate::smoke::smoke_check;
use crate::{config, duration};

/// Fills a frame in 16-bit colour: each half of the picture its own way.
fn paint(w: usize, h: usize, stacked: bool, first: impl Fn(usize, usize) -> u16, second: impl Fn(usize, usize) -> u16) -> Vec<u8> {
    let mut b = vec![0u8; w * h * 2];
    for y in 0..h {
        for x in 0..w {
            let in_first = if stacked { y < h / 2 } else { x < w / 2 };
            let v = if in_first { first(x, y) } else { second(x, y) };
            b[(y * w + x) * 2] = v as u8;
            b[(y * w + x) * 2 + 1] = (v >> 8) as u8;
        }
    }
    b
}

#[test]
fn screen_colours() {
    let busy = |x: usize, y: usize| ((x + y) % 50) as u16;
    let blank = |_: usize, _: usize| 7u16;
    let stacked = ipc::VideoHeader { width: 256, height: 384, format: engine::FORMAT_RGB565 };
    let (a, b) = screen_colors(stacked, &paint(256, 384, true, busy, blank));
    assert!(a >= 10 && b == 1, "stacked, lower screen blank: {a}, {b}");
    let (a, b) = screen_colors(stacked, &paint(256, 384, true, blank, busy));
    assert!(a == 1 && b >= 10, "stacked, upper screen blank: {a}, {b}");
    let side_by_side = ipc::VideoHeader { width: 512, height: 192, format: engine::FORMAT_RGB565 };
    let (a, b) = screen_colors(side_by_side, &paint(512, 192, false, busy, blank));
    assert!(a >= 10 && b == 1, "side by side, right screen blank: {a}, {b}");
}

#[test]
fn an_encrypted_game_is_refused_not_failed() {
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game.cia");
    // A CIA whose metadata says its content is encrypted.
    let mut b = vec![0u8; 0x8000];
    const CONTENT_LEN: usize = 0x100;
    b[0] = 0x20;
    b[1] = 0x20; // header size 0x2020
    b[16] = 0x64;
    b[17] = 0x0B; // table of contents size 0xB64
    b[24] = (CONTENT_LEN & 0xFF) as u8;
    b[25] = (CONTENT_LEN >> 8) as u8; // content size
    let tmd = 0x2040;
    b[tmd + 1] = 1;
    b[tmd + 2] = 0;
    b[tmd + 3] = 4; // RSA-2048 signature
    let rec = tmd + 0x140 + 0xC4 + 0x900;
    b[rec + 7] = 1; // encrypted
    b[rec + 14] = (CONTENT_LEN >> 8) as u8;
    b[rec + 15] = (CONTENT_LEN & 0xFF) as u8;
    std::fs::write(&rom, &b).unwrap();
    let c = Config { out: dir.path().to_path_buf(), runner: "a program that must never be started".into(), ..Config::default() };
    let j = Job {
        console: by_id("3ds").unwrap(),
        core: CoreRef { id: "azahar".into(), path: "unused".into() },
        game: rom.to_string_lossy().into_owned(),
        index: 1,
        smoke: false,
    };
    let r = check_game(&c, &j);
    assert!(r.outcome == OUTCOME_REFUSED && r.reason.contains("encrypted"), "{}: {}", r.outcome, r.reason);
}

#[test]
fn best_match_lines_up_recordings() {
    let a = [1u64, 2, 3, 4, 5, 6];
    let got = best_match(&a, &[3, 4, 5, 6], 5);
    assert!(got >= 0.9, "slid by two: {got}");
    let got = best_match(&a, &[9, 9, 9, 9], 5);
    assert!(got == 0.0, "nothing alike: {got}");
}

#[test]
fn report_folder_must_be_outside_a_checkout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    assert!(outside_repo(&dir.path().join("report")).is_err(), "a report folder inside a checkout should be refused");
}

#[test]
fn play_lone_bin_is_refused_not_failed() {
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game.bin");
    std::fs::write(&rom, b"fake ps2 game").unwrap();
    let c = Config { out: dir.path().to_path_buf(), runner: "a program that must never be started".into(), ..Config::default() };
    let j = Job {
        console: by_id("ps2").unwrap(),
        core: CoreRef { id: "play".into(), path: "unused".into() },
        game: rom.to_string_lossy().into_owned(),
        index: 1,
        smoke: false,
    };
    let r = check_game(&c, &j);
    assert!(r.outcome == OUTCOME_REFUSED && r.reason.contains("Play!"), "{}: {}", r.outcome, r.reason);
}

/// The report's lines keep the names the Go tool gave them, so a report from either reads in both.
#[test]
fn a_result_keeps_the_go_field_names() {
    let r = CheckResult { console: "nes".into(), core: "c".into(), outcome: OUTCOME_OK.into(), ..CheckResult::default() };
    let v: serde_json::Value = serde_json::to_value(&r).unwrap();
    let o = v.as_object().unwrap();
    for k in [
        "console",
        "core",
        "index",
        "outcome",
        "loadMs",
        "format",
        "fps",
        "targetFps",
        "maxGapMs",
        "frames",
        "dupes",
        "changes",
        "blankPercent",
        "maxColors",
        "sampleRate",
        "audioRatio",
        "audioPeak",
        "audioRms",
        "stateSize",
        "stateLoaded",
        "stateReplay",
        "inputReacts",
        "resume",
        "resumeMatch",
        "saveRam",
        "saveRamRestore",
        "cpuPercent",
        "peakMb",
        "exitCode",
        "quit",
        "quitMs",
        "seconds",
    ] {
        assert!(o.contains_key(k), "missing {k}");
    }
    for k in [
        "coreName",
        "coreVersion",
        "file",
        "reason",
        "warnings",
        "width",
        "height",
        "formats",
        "sizes",
        "screens",
        "touchReacts",
        "discs",
        "discChange",
        "log",
        "stderr",
        "shot",
    ] {
        assert!(!o.contains_key(k), "{k} is left out when empty");
    }
    let mut full = r.clone();
    full.warnings = vec!["slow".into()];
    full.screens = Some([3, 4]);
    let back: CheckResult = serde_json::from_str(&serde_json::to_string(&full).unwrap()).unwrap();
    assert_eq!(back, full);
}

#[test]
fn durations_read_and_write_as_go_does() {
    assert_eq!(duration::parse("2m").unwrap(), Duration::from_secs(120));
    assert_eq!(duration::parse("1m30s").unwrap(), Duration::from_secs(90));
    assert_eq!(duration::parse("1.5s").unwrap(), Duration::from_millis(1500));
    assert_eq!(duration::parse("250ms").unwrap(), Duration::from_millis(250));
    assert!(duration::parse("soon").is_err());
    assert!(duration::parse("30").is_err());
    assert_eq!(duration::show(Duration::from_secs(120)), "2m0s");
    assert_eq!(duration::show(Duration::from_secs(90)), "1m30s");
    assert_eq!(duration::show(Duration::from_secs(30)), "30s");
    assert_eq!(duration::show(Duration::from_millis(1500)), "1.5s");
    assert_eq!(duration::show(Duration::from_millis(250)), "250ms");
    assert_eq!(duration::show(Duration::from_secs(3600)), "1h0m0s");
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_command_line_reads_like_gos() {
    let Ok(Parsed::Run(c, rest)) = config::parse(&args(&[
        "-console",
        "nes",
        "--cores-dir=cores",
        "-out",
        "o",
        "-seconds",
        "2.5",
        "-hang",
        "10s",
        "-quick",
        "-shots=false",
        "-options",
        "a=1,b=2",
        "games",
        "@list",
    ])) else {
        panic!("the arguments should be read");
    };
    assert_eq!((c.console.as_str(), c.core.as_str()), ("nes", "all"));
    assert_eq!(c.cores_dir, PathBuf::from("cores"));
    assert_eq!(c.seconds, 2.5);
    assert_eq!(c.hang, Duration::from_secs(10));
    assert_eq!(c.load_timeout, Duration::from_secs(120));
    assert!(c.quick && !c.shots && !c.smoke && c.memory_mb == 2048 && c.every == 1);
    assert_eq!(c.options.get("b").map(String::as_str), Some("2"));
    assert_eq!(rest, args(&["games", "@list"]));
    assert!(config::parse(&args(&["-nonsense"])).is_err());
    assert!(config::parse(&args(&["-seconds"])).is_err());
    assert!(matches!(config::parse(&args(&["-h"])), Ok(Parsed::Help)));
}

/// A disc a cue sheet names is part of that game, so it is not listed on its own.
#[test]
fn a_cue_sheet_hides_the_tracks_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(d.join("a.cue"), "FILE \"A.BIN\" BINARY\n  TRACK 01 MODE2/2352\n").unwrap();
    std::fs::write(d.join("A.bin"), b"x").unwrap();
    std::fs::write(d.join("b.bin"), b"x").unwrap();
    std::fs::create_dir(d.join("bios")).unwrap();
    std::fs::write(d.join("bios").join("c.bin"), b"x").unwrap();
    let console = by_id("ps1").unwrap();
    let got = find_games(&[d.to_string_lossy().into_owned()], &console).unwrap();
    let names: Vec<String> = got.iter().map(|p| Path::new(p).file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&"a.cue".to_string()), "{names:?}");
    assert!(!names.contains(&"A.bin".to_string()), "{names:?}");
    assert!(!names.contains(&"c.bin".to_string()), "a bios folder is not searched: {names:?}");
}

// ------------------------------------------------------------------ end to end, in the real runner

fn lib_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{stem}.dylib")
    } else {
        format!("lib{stem}.so")
    }
}

/// The runner and the fake core, built once for the whole run, or why they could not be.
fn built() -> &'static Result<(String, PathBuf), String> {
    static B: OnceLock<Result<(String, PathBuf), String>> = OnceLock::new();
    B.get_or_init(|| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // target/<profile>/deps/<test> -> target/<profile>, and target
        let profile_dir = exe.parent().and_then(|p| p.parent()).ok_or("no target folder")?.to_path_buf();
        let target = profile_dir.parent().ok_or("no target folder")?.to_path_buf();
        let cargo = |args: &[&str]| -> Result<(), String> {
            let st = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
                .args(args)
                .env("CARGO_TARGET_DIR", &target)
                .status()
                .map_err(|e| e.to_string())?;
            if st.success() { Ok(()) } else { Err(format!("cargo {args:?} failed")) }
        };
        let runner = match std::env::var("WITTYPLAY_TEST_RUNNER") {
            Ok(p) => p,
            Err(_) => {
                cargo(&["build", "-q", "-p", "wittyplay-runner"])?;
                let name = if cfg!(windows) { "wittyplay-game-runner.exe" } else { "wittyplay-game-runner" };
                let built = profile_dir.join(name);
                if !built.exists() {
                    return Err("the runner could not be built".into());
                }
                built.to_string_lossy().into_owned()
            }
        };
        cargo(&["build", "-q", "-p", "wittyplay-fakecore", "--lib"])?;
        let core = profile_dir.join(lib_name("wittyplay_fakecore"));
        if !core.exists() {
            return Err("the fake core could not be built".into());
        }
        Ok((runner, core))
    })
}

/// A setup to run on: a report folder, a system folder, and one game file for the console.
fn setup(dir: &Path, runner: &str) -> Config {
    let out = dir.join("out");
    let system = dir.join("system");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&system).unwrap();
    Config {
        out,
        system_dir: system,
        runner: runner.into(),
        jobs: 1,
        memory_mb: 2048,
        every: 1,
        seconds: 2.0,
        load_timeout: Duration::from_secs(60),
        hang: Duration::from_secs(20),
        shots: true,
        ..Config::default()
    }
}

fn first_core(console: &str) -> String {
    by_id(console).unwrap().cores[0].id.clone()
}

#[test]
fn a_game_is_played_end_to_end() {
    let (runner, core) = match built() {
        Ok(b) => b,
        Err(e) => return eprintln!("skipped: {e}"),
    };
    let dir = tempfile::tempdir().unwrap();
    let c = setup(dir.path(), runner);
    let rom = dir.path().join("game.nes");
    std::fs::write(&rom, b"a small game").unwrap();
    let j = Job {
        console: by_id("nes").unwrap(),
        core: CoreRef { id: first_core("nes"), path: core.to_string_lossy().into_owned() },
        game: rom.to_string_lossy().into_owned(),
        index: 1,
        smoke: false,
    };
    let r = check_game(&c, &j);
    assert_eq!(r.outcome, OUTCOME_OK, "{}: {} {:?}", r.outcome, r.reason, r.stderr);
    assert!(r.frames > 0 && r.changes > 1 && r.max_colors > 1, "frames {} changes {} colours {}", r.frames, r.changes, r.max_colors);
    assert!(r.state_size > 0 && r.state_loaded, "the fake core keeps a state: size {} loaded {}", r.state_size, r.state_loaded);
    assert!(!r.shot.is_empty() && Path::new(&r.shot).exists(), "a picture should be saved");
    assert!(
        dir.path().join("out").read_dir().unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("run-")),
        "the work folder is removed"
    );
}

#[test]
fn a_core_is_smoke_checked_end_to_end() {
    let (runner, core) = match built() {
        Ok(b) => b,
        Err(e) => return eprintln!("skipped: {e}"),
    };
    let dir = tempfile::tempdir().unwrap();
    let c = setup(dir.path(), runner);
    let j = Job {
        console: by_id("nes").unwrap(),
        core: CoreRef { id: first_core("nes"), path: core.to_string_lossy().into_owned() },
        game: String::new(),
        index: 0,
        smoke: true,
    };
    let r = smoke_check(&c, &j);
    assert_eq!(r.outcome, OUTCOME_OK, "{}: {}", r.outcome, r.reason);
}
