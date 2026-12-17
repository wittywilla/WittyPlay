// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The hello a server checks a new version by, and leaving when the pipe closes.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[test]
fn hello() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_wittyplay-game-runner"));
    cmd.arg("--wms-helper").current_dir(dir.path()).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped());
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root);
    }
    let mut child = cmd.spawn().expect("the runner starts");
    let stdin = child.stdin.take().unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).expect("a line");
    let hello: serde_json::Value = serde_json::from_str(&line).expect("json");
    let man: serde_json::Value = serde_json::from_str(include_str!("../../../witty.json")).expect("the manifest");
    let api: i64 = man["api"].as_str().map_or_else(|| man["api"].as_i64().unwrap(), |s| s.parse().unwrap());
    assert!(hello["module"] == man["id"] && hello["version"] == man["version"] && hello["api"] == api, "it said {line}");
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let st = child.wait();
        let _ = tx.send((st, child));
    });
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok((st, _)) => assert!(st.expect("wait").success(), "it left badly"),
        Err(_) => panic!("it didn't leave when the pipe closed"),
    }
}
