// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The builds a release pins. `native.json` at the repository root lists every core and emulator
//! build the module may run (name, operating system, processor, kind, and at release the `sha256`
//! and `size`). A core is installed only if a build for this system is listed, and a download that
//! doesn't match a pin it carries is thrown away.

use serde::Deserialize;

use crate::util::{Error, Result};

/// `native.json` as it was when this crate was built.
const EMBEDDED: &str = include_str!("../../../native.json");

/// One pinned build.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Build {
    /// Its name; a core's id.
    pub name: String,
    /// `windows`, `linux` or `macos`.
    pub os: String,
    /// `x64`, `arm64` or `arm32`.
    pub arch: String,
    /// `core` or `program`.
    pub kind: String,
    /// The hash of the file, once the release has pinned it; empty before.
    pub sha256: String,
    /// The size of the file, once pinned; 0 before.
    pub size: u64,
}

/// The list of pinned builds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Builds {
    list: Vec<Build>,
}

impl Builds {
    /// The list this crate was built with, from `native.json`.
    pub fn embedded() -> Builds {
        Builds::parse(EMBEDDED).unwrap_or_default()
    }

    /// Reads a `native.json`, such as the one in the signed package the module runs from.
    pub fn parse(json: &str) -> Result<Builds> {
        #[derive(Deserialize)]
        struct File {
            builds: Vec<Build>,
        }
        let f: File = serde_json::from_str(json).map_err(|e| Error(format!("native.json can't be read: {e}")))?;
        Ok(Builds { list: f.builds })
    }

    /// Every build in the list.
    pub fn all(&self) -> &[Build] {
        &self.list
    }

    /// The core build for this system, if the list has one.
    pub fn core(&self, id: &str) -> Option<&Build> {
        let (os, arch) = platform()?;
        self.core_for(id, os, arch)
    }

    /// The core build for a given system, as `native.json` names them.
    pub fn core_for(&self, id: &str, os: &str, arch: &str) -> Option<&Build> {
        self.list.iter().find(|b| b.kind == "core" && b.name == id && b.os == os && b.arch == arch)
    }
}

/// This system as `native.json` names it, or `None` where no core is built.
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
}
