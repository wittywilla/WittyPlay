// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The emulators of the module's `builds.json` and `native.json` are the ones of the built-in list.

use serde_json::Value;

use crate::catalog::builtin;

fn builds() -> Vec<Value> {
    let doc: Value = serde_json::from_str(include_str!("../../../builds.json")).expect("builds.json");
    doc["builds"].as_array().expect("a list of builds").iter().filter(|b| b["kind"] == "program").cloned().collect()
}

fn native() -> Vec<Value> {
    serde_json::from_str(include_str!("../../../native.json")).expect("native.json")
}

/// `builds.json` names the operating systems and processors the way the cores do.
fn catalogue_names(os: &str, arch: &str) -> (String, String) {
    let os = if os == "darwin" { "macos" } else { os };
    let arch = if arch == "amd64" { "x64" } else { arch };
    (os.to_string(), arch.to_string())
}

#[test]
fn every_download_of_the_built_in_list_is_in_builds_json() {
    let programs = builds();
    let mut n = 0;
    for e in &builtin().unwrap().emulators {
        for a in &e.artifacts {
            n += 1;
            let (os, arch) = catalogue_names(&a.os, &a.arch);
            let b = programs
                .iter()
                .find(|b| b["name"] == e.id && b["os"] == os && b["arch"] == arch)
                .unwrap_or_else(|| panic!("{} {os}/{arch} is not in builds.json", e.id));
            assert_eq!(b["url"], a.url, "{} {os}/{arch}", e.id);
            assert_eq!(b["sha256"], a.sha256, "{} {os}/{arch}", e.id);
            assert_eq!(b["size"], a.size, "{} {os}/{arch}", e.id);
            assert_eq!(b["archive"], a.archive, "{} {os}/{arch}", e.id);
            assert_eq!(b["entry"].as_str().unwrap(), a.entry.replace('\\', "/"), "{} {os}/{arch}", e.id);
        }
    }
    assert_eq!(programs.len(), n, "builds.json has programs the built-in list does not");
}

#[test]
fn every_emulator_the_host_would_verify_is_in_native_json() {
    let list = native();
    for e in &builtin().unwrap().emulators {
        for a in &e.artifacts {
            let (os, _) = catalogue_names(&a.os, &a.arch);
            if os == "freebsd" || e.non_commercial {
                continue; // schema 7 has no name for it, or it is never installed
            }
            let arches: &[&str] = match a.arch.as_str() {
                "universal" => &["x86_64", "aarch64"],
                "amd64" => &["x86_64"],
                _ => &["aarch64"],
            };
            // The host looks a file up by its name, without folders.
            let name = a.entry.replace('\\', "/").rsplit('/').next().unwrap().to_string();
            for arch in arches {
                assert!(
                    list.iter().any(|n| n["name"] == name && n["os"] == os && n["arch"] == *arch && n["kind"] == "program"),
                    "{} ({name}) {os}/{arch} is not in native.json",
                    e.id
                );
            }
        }
    }
}
