// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! An administrator's own emulator program: one already installed on this server, by its owner,
//! from wherever they chose. It's how a console WittyPlay offers no emulator for is played (the
//! Switch), and how a FreeBSD server uses an emulator from its packages. WittyPlay downloads and
//! checks nothing for it, so the page that adds one says so; it runs in the same sandbox as any
//! other emulator, and only on this machine (or the local sandbox), never in a container.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::catalog::{Artifact, DISPLAY_X11, Emulator, Image, PLACEHOLDER, STREAM_PIPE, VALID_ID, find_builtin, go_arch, go_os};
use crate::error::{Error, Result};
use crate::install::Installed;
use crate::util::{is_local, write_atomic};

/// Starts the id of an administrator's own emulator.
pub const OWN_PREFIX: &str = "own-";

/// Most own programs a server keeps.
pub const MAX_OWN: usize = 32;

/// What an administrator says about their program.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Own {
    /// Its id, `own-` and a name.
    #[serde(default)]
    pub id: String,
    /// Its name.
    #[serde(default)]
    pub name: String,
    /// The consoles it plays.
    #[serde(default)]
    pub systems: Vec<String>,
    /// The program's full path on this server.
    #[serde(default)]
    pub program: PathBuf,
    /// Its command line, with `{game}`, `{config}`, `{bios}` and `{settings}` as in the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Where its settings files end up inside each person's folder for it.
    #[serde(default, rename = "configDir", skip_serializing_if = "String::is_empty")]
    pub config_dir: String,
    /// Says it's a build of an emulator in the list (an rpcs3 from FreeBSD's packages), so that
    /// emulator's settings and controller set-up apply to it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub like: String,
    /// When it was added, in Unix seconds.
    #[serde(default)]
    pub added: i64,
}

static OWN_LIST: RwLock<Vec<Own>> = RwLock::new(Vec::new());
static OWN_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").expect("a fixed pattern"));

/// Makes an id from a name.
pub fn own_id(name: &str) -> String {
    let lower = name.to_lowercase();
    let slug = OWN_SLUG.replace_all(&lower, "-");
    let mut s = slug.trim_matches('-').to_string();
    if s.len() > 40 {
        s.truncate(40);
    }
    if s.is_empty() {
        s = "emulator".into();
    }
    format!("{OWN_PREFIX}{s}")
}

/// Holds an own program to what can safely be run: a real program file the server can see, a
/// name, consoles by WittyPlay's ids, and a command line with no line breaks.
pub fn check_own(mut o: Own, console_ok: Option<&dyn Fn(&str) -> bool>) -> Result<Own> {
    o.name = o.name.trim().to_string();
    if o.name.is_empty() || o.name.chars().count() > 60 || o.name.contains(['\0', '\r', '\n']) {
        return Err(Error::msg("give it a name of up to 60 characters"));
    }
    if o.id.is_empty() {
        o.id = own_id(&o.name);
    }
    if !o.id.starts_with(OWN_PREFIX) || !VALID_ID.is_match(&o.id) {
        return Err(Error::msg("that isn't an own program's id"));
    }
    if o.systems.is_empty() || o.systems.len() > 8 {
        return Err(Error::msg("choose the consoles it plays, up to eight"));
    }
    for s in &o.systems {
        if console_ok.is_some_and(|ok| !ok(s)) {
            return Err(Error::msg(format!("{s:?} isn't a console on this server")));
        }
    }
    if !o.program.is_absolute() || clean(&o.program) != o.program {
        return Err(Error::msg("give the program's full path on this server"));
    }
    let st = std::fs::metadata(&o.program).map_err(|e| Error::msg(format!("the program isn't there: {e}")))?;
    if !st.is_file() {
        return Err(Error::msg("that path isn't a program file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if st.permissions().mode() & 0o111 == 0 {
            return Err(Error::msg("that file isn't marked as a program that can run"));
        }
    }
    if o.args.len() > 32 {
        return Err(Error::msg("too many arguments"));
    }
    if o.args.iter().any(|a| a.len() > 512 || a.contains(['\0', '\r', '\n'])) {
        return Err(Error::msg("an argument is too long or has a line break"));
    }
    if !o.config_dir.is_empty() && !is_local(&o.config_dir) {
        return Err(Error::msg("the settings folder must be inside each person's own folder"));
    }
    if !o.like.is_empty() && find_builtin(&o.like).is_none() {
        return Err(Error::msg(format!("there's no emulator {:?} in the list", o.like)));
    }
    if o.added == 0 {
        o.added = crate::manual::now();
    }
    Ok(o)
}

/// Go's `filepath.Clean` of an absolute path.
fn clean(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Makes these the administrator's own programs, which [`crate::find`] and [`crate::for_system`]
/// then know.
pub fn set_own(list: &[Own]) {
    *OWN_LIST.write().unwrap_or_else(|e| e.into_inner()) = list.to_vec();
}

/// The administrator's own programs.
pub fn own_list() -> Vec<Own> {
    OWN_LIST.read().unwrap_or_else(|e| e.into_inner()).clone()
}

impl Own {
    /// An own program as a list entry: no downloads, nothing to pin, its own command line as this
    /// machine's one artifact, and the settings of the emulator it's like.
    pub fn emulator(&self) -> Emulator {
        let mut e = Emulator {
            id: self.id.clone(),
            name: self.name.clone(),
            systems: self.systems.clone(),
            license: "Unknown (your own program)".into(),
            version: "own".into(),
            display: DISPLAY_X11.into(),
            stream: STREAM_PIPE.into(),
            args: self.args.clone(),
            own: true,
            image: Image { digest: PLACEHOLDER.into(), ..Default::default() },
            ..Default::default()
        };
        if let Some(like) = find_builtin(&self.like) {
            e.settings = like.settings;
            e.requires = like.requires;
            e.players = like.players;
            e.bios = like.bios;
            e.needs_bios = like.needs_bios;
            e.like = like.id;
            if e.args.is_empty() {
                e.args = like.args;
            }
        }
        e.artifacts = vec![Artifact {
            os: go_os().into(),
            arch: go_arch().into(),
            archive: "own".into(),
            entry: self.program.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            config_dir: self.config_dir.clone(),
            args: self.args.clone(),
            ..Default::default()
        }];
        e
    }

    /// An own program as the installer records one: its folder and its file.
    pub fn installed(&self) -> Installed {
        Installed {
            id: self.id.clone(),
            version: "own".into(),
            dir: self.program.parent().unwrap_or(Path::new("/")).to_path_buf(),
            entry: self.program.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            sha256: String::new(),
            source: "own".into(),
            installed_at: self.added,
            unverified: false,
        }
    }
}

pub(crate) fn find_own(id: &str) -> Option<Emulator> {
    OWN_LIST.read().unwrap_or_else(|e| e.into_inner()).iter().find(|o| o.id == id).map(Own::emulator)
}

pub(crate) fn own_for(system: &str) -> Vec<Emulator> {
    OWN_LIST.read().unwrap_or_else(|e| e.into_inner()).iter().filter(|o| o.systems.iter().any(|s| s == system)).map(Own::emulator).collect()
}

/// Reads the own programs kept in a file; a missing file is none.
pub fn load_own(path: &Path) -> Result<Vec<Own>> {
    let b = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut list: Vec<Own> =
        serde_json::from_slice(&b).map_err(|e| Error::msg(format!("the list of your own emulator programs is unreadable: {e}")))?;
    list.truncate(MAX_OWN);
    Ok(list)
}

/// Keeps the own programs in a file.
pub fn save_own(path: &Path, list: &[Own]) -> Result<()> {
    let b = serde_json::to_vec_pretty(list).map_err(|e| Error::msg(e.to_string()))?;
    if let Some(dir) = path.parent() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(dir)?;
    }
    write_atomic(path, &b, 0o600)
}
