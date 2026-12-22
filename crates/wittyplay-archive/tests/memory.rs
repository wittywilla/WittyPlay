// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A small file must cost little to read, however it was compressed: this runs on servers with very
//! little memory.
//!
//! The Go test counted what the decoder allocated. Here the decoding is done by the worker process,
//! so the measure is the worker's own peak: the operating system's record of the largest resident
//! set among the children this process has waited for. This test is in a file of its own so that
//! no other test's worker is among them, and it has a single test for the same reason.

#![cfg(unix)]

#[path = "../src/testutil.rs"]
mod testutil;

use std::path::Path;

use nix::sys::resource::{UsageWho, getrusage};
use testutil::*;
use tokio_util::sync::CancellationToken;
use wittyplay_archive::{Want, set_worker_program, unpack};

/// What the worker may peak at, to read a small file.
const LIMIT: usize = 128 << 20;

/// The largest resident set of any child this process has waited for, in bytes.
fn children_peak() -> usize {
    let peak = getrusage(UsageWho::RUSAGE_CHILDREN).map_or(0, |u| u.max_rss()) as usize;
    // Bytes on macOS, kilobytes elsewhere.
    if cfg!(target_os = "macos") { peak } else { peak << 10 }
}

fn unpack_one(path: &Path, dst: &Path, name: &str) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let w = [Want { name: name.into(), out: "game.sfc".into() }];
    rt.block_on(unpack(&CancellationToken::new(), path, dst, &w, 1 << 30)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

#[test]
fn small_files_take_little_memory() {
    set_worker_program(env!("CARGO_BIN_EXE_wittyplay-archive-worker"));
    assert_eq!(children_peak(), 0, "a child was waited for before the test began");
    let dir = tempfile::tempdir().unwrap();
    let rom = b"the game".repeat(1024);
    let mut cases: Vec<(&str, std::path::PathBuf, &str)> = vec![
        ("a.sfc.gz", write(&dir.path().join("a.sfc.gz"), &gz_bytes(&rom, "")), "a.sfc"),
        ("a.sfc.xz", write(&dir.path().join("a.sfc.xz"), &xz_bytes(&rom)), "a.sfc"),
        ("a.sfc.zst", write(&dir.path().join("a.sfc.zst"), &zst_bytes(&rom)), "a.sfc"),
    ];
    for f in ["cart.7z", "zstd.7z", "brotli.7z"] {
        cases.push((f, copy_fixture(dir.path(), f), if f == "cart.7z" { "Game (USA).sfc" } else { "Game.sfc" }));
    }
    let mut seen = 0;
    for (label, path, name) in &cases {
        let out = dir.path().join(format!("out-{label}"));
        std::fs::create_dir(&out).unwrap();
        unpack_one(path, &out, name);
        assert!(out.join("game.sfc").exists(), "{label}: nothing was unpacked");
        // The record is of the largest so far, so this is the peak of every worker up to here.
        let peak = children_peak();
        assert!(peak >= seen, "{label}: the peak went down");
        assert!(peak <= LIMIT, "{label}: the worker used {} MB to read a {} KB file", peak >> 20, rom.len() >> 10);
        seen = peak;
    }
    // The measure is real: a process that has run has a resident set.
    assert!(seen > 0, "no worker's memory was measured");
    eprintln!("the largest worker peaked at {} MB", seen >> 20);
}
