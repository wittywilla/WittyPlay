// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! For tests: finds the programs of this workspace a test needs, and builds one that isn't there.
//! One that can't be had fails the test: a test that quietly does nothing proves nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// Builds started by this process take turns.
static TURN: Mutex<()> = Mutex::new(());

/// The folder cargo puts programs in: the one that holds the `deps` or `build` folder this test
/// program is somewhere under.
fn profile_dir(exe: &Path) -> Option<&Path> {
    exe.ancestors().find(|d| d.file_name().is_some_and(|n| n == "deps" || n == "build"))?.parent()
}

/// The folder this workspace's programs are built into (`target/debug`).
///
/// # Panics
/// When this test program isn't in one of cargo's folders.
pub fn folder() -> PathBuf {
    let exe = std::env::current_exe().expect("this test program's own path");
    profile_dir(&exe).unwrap_or_else(|| panic!("{} isn't in a folder of cargo's", exe.display())).to_path_buf()
}

/// The program `bin` of the package `package`.
///
/// # Panics
/// When it isn't built and can't be.
pub fn program(package: &str, bin: &str) -> PathBuf {
    built(&format!("{bin}{}", std::env::consts::EXE_SUFFIX), &["-p", package, "--bin", bin])
}

/// The shared library `lib` of the package `package`.
///
/// # Panics
/// When it isn't built and can't be.
pub fn library(package: &str, lib: &str) -> PathBuf {
    let name = format!("{}{lib}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    built(&name, &["-p", package, "--lib"])
}

/// A file in the folder of programs, built with these arguments when it isn't there: `cargo test
/// --workspace` built the programs already, and a test of one crate alone gets here.
fn built(name: &str, args: &[&str]) -> PathBuf {
    let dir = folder();
    let path = dir.join(name);
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    if !path.exists() {
        let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        build.args(["build", "-q"]).args(args);
        if dir.file_name().is_some_and(|n| n == "release") {
            build.arg("--release");
        }
        if let Some(target) = dir.parent() {
            build.env("CARGO_TARGET_DIR", target);
        }
        let done = build.status().unwrap_or_else(|e| panic!("cargo can't be run to build {name}: {e}"));
        assert!(done.success() && path.exists(), "{name} could not be built: try cargo build {}", args.join(" "));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::profile_dir;
    use std::path::Path;

    #[test]
    fn the_folder_of_programs_is_found_in_both_of_cargos_layouts() {
        for exe in ["/t/debug/deps/wittyplay-1f", "/t/debug/build/wittyplay/1f/out/wittyplay-1f"] {
            assert_eq!(profile_dir(Path::new(exe)), Some(Path::new("/t/debug")), "{exe}");
        }
        assert_eq!(profile_dir(Path::new("/usr/bin/true")), None);
    }
}
