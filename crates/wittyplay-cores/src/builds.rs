// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The builds a release pins. `builds.json` at the repository root lists every core and emulator
//! build the module may run (name, operating system, processor, kind, and at release the `sha256`
//! and `size`). A core is installed only if a build for this system is listed, and a download that
//! doesn't match a pin it carries is thrown away.
//!
//! What the host runs is listed in `native.json` (schema 7), made from this list by
//! `scripts/pin-native.mjs`: a core is the entry named [`file_name`](crate::util::file_name) of its
//! id, `<id>_libretro.<ext>`, for the operating system's extension and the architecture as
//! `x86_64` or `aarch64`, and the host checks the file the module hands it against that entry.

use serde::Deserialize;

use crate::util::{Error, Result};

/// `builds.json` as it was when this crate was built.
const EMBEDDED: &str = include_str!("../../../builds.json");

/// One pinned build.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Build {
    /// Its name; a core's id.
    pub name: String,
    /// `windows`, `linux` or `macos` (a program may be for `freebsd`, which `native.json` has no name for).
    pub os: String,
    /// `x64`, `arm64` or `arm32`; a program may also be `universal` (a Mac's both).
    pub arch: String,
    /// `core` or `program`.
    pub kind: String,
    /// The hash of a program's download, as the emulator list has it; empty for a core, whose
    /// hash is only in `native.json`.
    pub sha256: String,
    /// The size of a program's download; 0 for a core.
    pub size: u64,
    /// A program's archive kind (`zip`, `7z`, `appimage`, ...); empty for a core.
    pub archive: String,
    /// The program inside its archive, with forward slashes: its last part is its name in `native.json`.
    pub entry: String,
    /// Why the build is catalogued but kept out of `native.json`; empty for one that is in it.
    pub unlisted: String,
}

/// The list of pinned builds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Builds {
    list: Vec<Build>,
    support: Vec<Support>,
}

/// The pinned download of a core's support files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Support {
    /// The archive's name, without `.zip`.
    pub name: String,
    /// Its hash; empty until a release pins it, and then nothing is installed.
    pub sha256: String,
    /// Its size.
    pub size: u64,
}

impl Builds {
    /// The list this crate was built with, from `builds.json`.
    pub fn embedded() -> Builds {
        Builds::parse(EMBEDDED).unwrap_or_default()
    }

    /// Reads a `builds.json`.
    pub fn parse(json: &str) -> Result<Builds> {
        #[derive(Deserialize)]
        struct File {
            builds: Vec<Build>,
            #[serde(default)]
            support: Vec<Support>,
        }
        let f: File = serde_json::from_str(json).map_err(|e| Error(format!("builds.json can't be read: {e}")))?;
        Ok(Builds { list: f.builds, support: f.support })
    }

    /// Every build in the list.
    pub fn all(&self) -> &[Build] {
        &self.list
    }

    /// The pin of a core's support files, if a release has one.
    pub fn support(&self, name: &str) -> Option<&Support> {
        self.support.iter().find(|s| s.name == name && !s.sha256.is_empty())
    }

    /// The core build for this system, if the list has one.
    pub fn core(&self, id: &str) -> Option<&Build> {
        let (os, arch) = platform()?;
        self.core_for(id, os, arch)
    }

    /// The core build for a given system, as `builds.json` names them.
    pub fn core_for(&self, id: &str, os: &str, arch: &str) -> Option<&Build> {
        self.list.iter().find(|b| b.kind == "core" && b.name == id && b.os == os && b.arch == arch)
    }
}

/// This system as `builds.json` names it, or `None` where no core is built.
pub fn platform() -> Option<(&'static str, &'static str)> {
    let os = match std::env::consts::OS {
        "windows" => "windows",
        "linux" => "linux",
        "macos" => "macos",
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "arm" => "arm32",
        _ => return None,
    };
    Some((os, arch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_list_has_cores_for_the_usual_systems() {
        let b = Builds::embedded();
        assert!(b.core_for("fceumm", "linux", "x64").is_some());
        assert!(b.core_for("fceumm", "macos", "arm64").is_some());
        assert!(b.core_for("fceumm", "windows", "x64").is_some());
        assert!(b.core_for("not_a_core", "linux", "x64").is_none());
        assert!(b.core_for("fceumm", "linux", "mips").is_none());
        // A program of the same name is not a core.
        assert!(b.all().iter().any(|x| x.kind == "program"));
    }

    #[test]
    fn a_broken_list_is_an_error() {
        assert!(Builds::parse("{").is_err());
        assert!(Builds::parse(r#"{"builds": []}"#).unwrap().all().is_empty());
    }

    /// One entry of `native.json`, as schemas/7/native.json has it.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Native {
        name: String,
        sha256: String,
        os: String,
        arch: String,
        kind: String,
        size: u64,
    }

    fn native() -> Vec<Native> {
        serde_json::from_str(include_str!("../../../native.json")).expect("native.json is a list of entries")
    }

    fn ext(os: &str) -> &'static str {
        match os {
            "windows" => ".dll",
            "macos" => ".dylib",
            _ => ".so",
        }
    }

    fn schema_arch(arch: &str) -> Option<&'static str> {
        match arch {
            "x64" => Some("x86_64"),
            "arm64" => Some("aarch64"),
            _ => None,
        }
    }

    #[test]
    fn native_json_follows_schema_7() {
        let list = native();
        assert!(!list.is_empty() && list.len() <= 4096);
        let mut seen = std::collections::HashSet::new();
        for e in &list {
            let who = format!("{} {}/{}", e.name, e.os, e.arch);
            assert!(["linux", "macos", "windows"].contains(&e.os.as_str()), "{who}: os");
            assert!(["x86_64", "aarch64"].contains(&e.arch.as_str()), "{who}: arch");
            assert!(["library", "program"].contains(&e.kind.as_str()), "{who}: kind");
            assert!(e.sha256.len() == 64 && e.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{who}: sha256");
            assert!(e.size > 0 && e.size <= 4 << 30, "{who}: size");
            let ok = !e.name.is_empty()
                && e.name.len() <= 128
                && e.name.starts_with(|c: char| c.is_ascii_alphanumeric())
                && e.name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
            assert!(ok, "{who}: name");
            assert!(seen.insert((e.name.clone(), e.os.clone(), e.arch.clone())), "{who}: listed twice");
        }
    }

    #[test]
    fn every_build_the_module_would_verify_is_in_native_json() {
        let list = native();
        let has = |name: &str, os: &str, arch: &str, kind: &str| {
            list.iter().any(|e| e.name == name && e.os == os && e.arch == arch && e.kind == kind)
        };
        let mut want = 0;
        for b in Builds::embedded().all() {
            if !b.unlisted.is_empty() || !["windows", "linux", "macos"].contains(&b.os.as_str()) {
                continue; // no schema 7 name (FreeBSD)
            }
            let arches: &[&str] = match b.arch.as_str() {
                "universal" => &["x86_64", "aarch64"],
                a => match schema_arch(a) {
                    Some(a) => &[a][..],
                    None => continue, // 32-bit ARM has none
                },
            };
            for arch in arches {
                want += 1;
                if b.kind == "core" {
                    let name = format!("{}_libretro{}", b.name, ext(&b.os));
                    assert!(has(&name, &b.os, arch, "library"), "{name} {}/{arch} is not in native.json", b.os);
                } else {
                    assert_eq!(b.kind, "program");
                    let name = b.entry.rsplit('/').next().unwrap_or_default();
                    assert!(has(name, &b.os, arch, "program"), "{} ({name}) {}/{arch} is not in native.json", b.name, b.os);
                }
            }
        }
        assert_eq!(list.len(), want, "native.json lists builds builds.json does not have");
    }

    #[test]
    fn the_name_this_host_is_asked_to_verify_is_listed() {
        // What the manager stages and hands to the host is `file_name(id)`; the host looks it up by
        // that name and its own os and arch.
        let (os, arch) = platform().expect("a platform with builds");
        let Some(arch) = schema_arch(arch) else { return }; // 32-bit ARM has no schema 7 name
        let list = native();
        let b = Builds::embedded();
        let mut cores = 0;
        for c in b.all().iter().filter(|c| c.kind == "core" && c.os == os && schema_arch(&c.arch) == Some(arch)) {
            cores += 1;
            let name = crate::util::file_name(&c.name);
            assert!(list.iter().any(|e| e.name == name && e.os == os && e.arch == arch && e.kind == "library"), "{name}");
        }
        assert!(cores > 0);
    }
}
