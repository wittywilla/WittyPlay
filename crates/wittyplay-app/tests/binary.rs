// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The program itself, with no window (`--check` and `--no-window`): it starts, answers, refuses a
//! second copy, and ends with nothing left running.

use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn module_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn module_program() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    if let Some(p) = wittyplay_app::paths::module_program(None, &exe) {
        return p;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo).args(["build", "-q", "-p", "wittyplay"]).current_dir(module_dir()).status().unwrap();
    assert!(built.success(), "the module's program didn't build");
    wittyplay_app::paths::module_program(None, &exe).expect("the module's program is beside the test's")
}

fn app(data: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_wittyplay-app"));
    c.arg("--data").arg(data).arg("--module-dir").arg(module_dir()).arg("--module").arg(module_program());
    c
}

fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).split_whitespace().any(|w| w == pid.to_string())
    } else {
        Command::new("kill").args(["-0", &pid.to_string()]).output().is_ok_and(|o| o.status.success())
    }
}

/// `--check` starts the host and the module, sees them answer, stops, and leaves no program of the
/// module running.
#[test]
fn check_answers_and_leaves_nothing_running() {
    let data = tempfile::tempdir().unwrap();
    let out = app(data.path()).arg("--check").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said} {}", String::from_utf8_lossy(&out.stderr));
    let json = said.strip_prefix("ok ").and_then(|s| s.rsplit_once(" at ")).map(|(j, _)| j).unwrap_or_else(|| panic!("{said}"));
    let health: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(health["route"], 200, "{health}");
    let pid = health["module"].as_u64().expect("the module ran") as u32;
    assert!(!alive(pid), "the module's program {pid} is still running");
}

/// A second copy is refused while the first runs. Asked to stop, the first ends with success, and
/// a copy can run again.
#[cfg(unix)]
#[test]
fn one_copy_runs_at_a_time_and_stops_when_asked() {
    let data = tempfile::tempdir().unwrap();
    let mut first = app(data.path()).arg("--no-window").stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(first.stdout.take().unwrap()).lines();
    let said = lines.next().expect("it says where it is").unwrap();
    assert!(said.starts_with("WittyPlay is at http://127.0.0.1:"), "{said}");
    let second = app(data.path()).arg("--no-window").output().unwrap();
    assert_eq!(second.status.code(), Some(75), "{}", String::from_utf8_lossy(&second.stderr));
    assert!(String::from_utf8_lossy(&second.stderr).contains("already running"));
    let asked = Command::new("kill").args(["-TERM", &first.id().to_string()]).status().unwrap();
    assert!(asked.success());
    assert!(first.wait().unwrap().success());
    let again = app(data.path()).arg("--check").output().unwrap();
    assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stderr));
}

/// On Windows a program is stopped by the system, not asked: the second copy is still refused.
#[cfg(windows)]
#[test]
fn a_second_copy_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let mut first = app(data.path()).arg("--no-window").stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(first.stdout.take().unwrap()).lines();
    assert!(lines.next().expect("it says where it is").unwrap().starts_with("WittyPlay is at"));
    let second = app(data.path()).arg("--no-window").output().unwrap();
    assert_eq!(second.status.code(), Some(75));
    first.kill().unwrap();
    first.wait().unwrap();
}
