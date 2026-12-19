// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Emulators an administrator installs themselves. Some emulators are in the list with everything
//! WittyPlay knows about them (their settings, controllers, firmware, command line) and no
//! download at all: the Switch's and the Switch 2's. WittyPlay never fetches one; an
//! administrator installs it from its own project and points the server at it, and WittyPlay
//! checks the program is that emulator and notes its version. From then on it plays like any
//! other.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::catalog::{Artifact, Emulator, Placement, find};
use crate::error::{Error, Result};
use crate::install::{Installed, Installer};
use crate::util::{expand_env, glob, path_match};

/// Marks an install the administrator made themselves.
pub const SOURCE_MANUAL: &str = "manual";

/// Says how to recognise an emulator installed by hand.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Manual {
    /// The project's own page, shown to the administrator. Never fetched.
    #[serde(default)]
    pub download: String,
    /// The program's file names on each system (`GOOS`), as `path.Match` patterns:
    /// `Ryujinx.exe`, `ryujinx-*.AppImage`.
    #[serde(default)]
    pub programs: BTreeMap<String, Vec<String>>,
    /// A Mac app's `CFBundleIdentifier`, any of which proves it.
    #[serde(default, rename = "bundleIds", skip_serializing_if = "Vec::is_empty")]
    pub bundle_ids: Vec<String>,
    /// Where people install it, per system, tried in order by [`detect`]. `~` is the home
    /// folder; `$NAME` a variable of the module's environment.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub look: BTreeMap<String, Vec<String>>,
    /// A regular expression whose first group is the version, matched against the program's file
    /// name (a Linux AppImage's name carries it).
    #[serde(default, rename = "versionFrom", skip_serializing_if = "String::is_empty")]
    pub version_from: String,
    /// Things to say beside it: the state of what it plays.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Files one of which sits beside the program (inside a Mac app, beside its program) when the
    /// name and the bundle identifier aren't enough to tell it apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<String>,
    /// Per system, what an artifact says for a download: its command line.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, Vec<String>>,
    /// Per system, where its settings files are in the person's own folder.
    #[serde(default, rename = "configDir", skip_serializing_if = "BTreeMap::is_empty")]
    pub config_dir: BTreeMap<String, String>,
    /// The systems on which it keeps its data beside its program (each person then runs a copy of
    /// their own).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub portable: Vec<String>,
    /// Per system, the keys and firmware it looks for in its own data folder, copied there from
    /// the server's BIOS folder before a start.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub place: BTreeMap<String, Vec<Placement>>,
}

impl Emulator {
    /// What a download's artifact would say, for an emulator added by hand on `goos`: its command
    /// line, its settings folder and whether it's portable.
    pub fn manual_artifact(&self, goos: &str) -> Option<Artifact> {
        let m = self.manual.as_ref()?;
        Some(Artifact {
            os: goos.to_string(),
            args: m.args.get(goos).cloned().unwrap_or_default(),
            config_dir: m.config_dir.get(goos).cloned().unwrap_or_default(),
            portable: m.portable.iter().any(|p| p == goos),
            ..Default::default()
        })
    }

    /// The keys and firmware to copy for `goos`: the emulator's own, then a manual install's for
    /// that system. Each is relative to the person's own folder for the emulator.
    pub fn placements(&self, goos: &str) -> Vec<Placement> {
        let mut out = self.place.clone();
        if let Some(m) = &self.manual
            && let Some(p) = m.place.get(goos)
        {
            out.extend(p.iter().cloned());
        }
        out
    }
}

/// A program that was checked to be the emulator.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Identified {
    /// The program to run.
    pub program: PathBuf,
    /// The folder it's run from, given read-only.
    pub dir: PathBuf,
    /// The program, relative to `dir`.
    pub entry: String,
    /// Its version, when it says.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// What showed it's the emulator, for the log: "bundle identifier", "file name", or "file name
    /// and a file beside it".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub how: String,
}

/// Checks a path is this emulator, on this system: a Mac app bundle (or the program inside one)
/// whose bundle identifier is the emulator's, or a program whose name is. It says in words
/// what's wrong when it isn't.
pub fn identify(e: &Emulator, p: &Path) -> Result<Identified> {
    identify_for(e, p, crate::catalog::go_os())
}

/// [`identify`] for the system the emulator will run on, which for a container is Linux whatever
/// the server runs on: a Linux AppImage on a Mac's disk, for Docker Desktop.
pub fn identify_for(e: &Emulator, p: &Path, goos: &str) -> Result<Identified> {
    let Some(man) = &e.manual else {
        return Err(Error::msg(format!("{} isn't added by hand", e.name)));
    };
    if p.as_os_str().is_empty() || !p.is_absolute() {
        return Err(Error::msg("give the program's full path on this server"));
    }
    let p = clean_path(p);
    let st = fs::metadata(&p).map_err(|err| Error::msg(format!("nothing is there: {err}")))?;
    // A Mac app: the bundle, or a program inside it.
    if let Some(bundle) = app_bundle(&p) {
        return identify_bundle(e, man, &bundle);
    }
    let programs: &[String] = man.programs.get(goos).map(Vec::as_slice).unwrap_or(&[]);
    if st.is_dir() {
        // A folder: the program in it.
        for pat in programs {
            if let Some(m) = list_matching(&p, pat).into_iter().next() {
                return identify_for(e, &m, goos);
            }
        }
        return Err(Error::msg(format!("there's no {} program in that folder", e.name)));
    }
    if !st.is_file() {
        return Err(Error::msg("that isn't a program file"));
    }
    let base = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if !matches_any(programs, &base) {
        return Err(Error::msg(format!("{base} isn't {}'s program on this system (it's called {})", e.name, programs.join(" or "))));
    }
    if goos != "windows" && !is_executable(&st) {
        return Err(Error::msg("that file isn't marked as a program that can run"));
    }
    let dir = p.parent().unwrap_or(Path::new("/")).to_path_buf();
    if !beside_ok(man, &dir, &base) {
        return Err(Error::msg(format!("{base} has that name, but nothing beside it says it's {} ({})", e.name, man.beside.join(" or "))));
    }
    let mut how = "file name";
    if !man.beside.is_empty() && !base.to_lowercase().ends_with(".appimage") {
        how = "file name and a file beside it";
    }
    let mut id = Identified { program: p.clone(), dir, entry: base.clone(), version: String::new(), how: how.into() };
    if !man.version_from.is_empty()
        && let Ok(re) = Regex::new(&man.version_from)
        && let Some(m) = re.captures(&base).and_then(|c| c.get(1))
    {
        id.version = m.as_str().to_string();
    }
    if id.version.is_empty() {
        id.version = crate::version::file_version(&p);
    }
    Ok(id)
}

#[cfg(unix)]
fn is_executable(st: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    st.permissions().mode() & 0o111 != 0
}
#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    true
}

/// Go's `filepath.Clean` for the paths this reads: `.` and `..` parts folded, no trailing slash.
fn clean_path(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The names in `dir` that match `pat`, sorted.
fn list_matching(dir: &Path, pat: &str) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names.into_iter().filter(|n| path_match(pat, n).unwrap_or(false)).map(|n| dir.join(n)).collect()
}

/// Says one of the files that prove the emulator is beside its program, when it names any. An
/// AppImage carries them inside, where they can't be seen: its name has to do.
fn beside_ok(man: &Manual, dir: &Path, program: &str) -> bool {
    if man.beside.is_empty() || program.to_lowercase().ends_with(".appimage") {
        return true;
    }
    man.beside.iter().any(|f| fs::metadata(dir.join(f)).is_ok())
}

fn matches_any(pats: &[String], name: &str) -> bool {
    pats.iter().any(|pat| path_match(&pat.to_lowercase(), &name.to_lowercase()).unwrap_or(false))
}

/// The `.app` folder `p` is or is inside, if any.
fn app_bundle(p: &Path) -> Option<PathBuf> {
    for d in p.ancestors() {
        if d.to_string_lossy().to_lowercase().ends_with(".app")
            && fs::metadata(d.join("Contents").join("Info.plist")).is_ok_and(|m| m.is_file())
        {
            return Some(d.to_path_buf());
        }
    }
    None
}

/// Reads a Mac app's Info.plist for its identifier, program and version.
fn identify_bundle(e: &Emulator, man: &Manual, bundle: &Path) -> Result<Identified> {
    let info = read_plist(&bundle.join("Contents").join("Info.plist"))
        .map_err(|err| Error::msg(format!("the app's Info.plist can't be read: {err}")))?;
    let ident = info.get("CFBundleIdentifier").cloned().unwrap_or_default();
    if !man.bundle_ids.contains(&ident) {
        return Err(Error::msg(format!("that app is {ident:?}, not {}", e.name)));
    }
    let exe = info.get("CFBundleExecutable").cloned().unwrap_or_default();
    if exe.is_empty() || exe.contains(['/', '\\']) {
        return Err(Error::msg("the app doesn't name its program"));
    }
    let prog = bundle.join("Contents").join("MacOS").join(&exe);
    if !fs::metadata(&prog).is_ok_and(|m| m.is_file()) {
        return Err(Error::msg("the app's program is missing"));
    }
    if !beside_ok(man, prog.parent().unwrap_or(Path::new("/")), &exe) {
        return Err(Error::msg(format!("that app is {ident:?}, but nothing in it says it's {}", e.name)));
    }
    // Some keep the real version in the long string and leave the short one behind.
    let mut version = info.get("CFBundleLongVersionString").cloned().unwrap_or_default();
    if version.is_empty() {
        version = info.get("CFBundleShortVersionString").cloned().unwrap_or_default();
    }
    let parent = bundle.parent().unwrap_or(Path::new("/")).to_path_buf();
    let rel = prog.strip_prefix(&parent).unwrap_or(&prog).to_string_lossy().replace('\\', "/");
    Ok(Identified { program: prog, dir: parent, entry: rel, version, how: "bundle identifier".into() })
}

/// Reads a property list's string values, XML or binary, with the Mac's own plutil for the
/// binary kind.
fn read_plist(p: &Path) -> Result<HashMap<String, String>> {
    if let Ok(b) = fs::read(p)
        && b.len() < 1 << 20
        && let Some(out) = xml_plist(&b)
    {
        return Ok(out);
    }
    let out =
        Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-"]).arg(p).output().map_err(|e| Error::msg(e.to_string()))?;
    if !out.status.success() {
        return Err(Error::msg("plutil couldn't read it"));
    }
    let m: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&out.stdout).map_err(|e| Error::msg(e.to_string()))?;
    Ok(m.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect())
}

/// Reads the string values of an XML property list's top-level dictionary, which is all an app's
/// identifier, program and version need.
fn xml_plist(b: &[u8]) -> Option<HashMap<String, String>> {
    let s = String::from_utf8_lossy(b);
    if !s.contains("<plist") {
        return None;
    }
    let re = Regex::new(r"<key>([^<]{1,200})</key>\s*<string>([^<]{0,400})</string>").expect("a fixed pattern");
    let mut out = HashMap::new();
    for m in re.captures_iter(&s) {
        out.entry(m[1].to_string()).or_insert_with(|| m[2].trim().to_string());
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Looks in `drop` (a folder of the module's own an administrator puts it in: the only way in
/// for a server in a container), then, on this system, where people install it, and answers the
/// first that is it. `goos` is the system it will run on.
pub fn detect(e: &Emulator, drop: Option<&Path>, goos: &str) -> Option<Identified> {
    let man = e.manual.as_ref()?;
    if let Some(drop) = drop.filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(id) = identify_for(e, drop, goos) {
            return Some(id);
        }
        if let Ok(rd) = fs::read_dir(drop) {
            let mut names: Vec<_> = rd.filter_map(|d| d.ok()).map(|d| d.file_name()).collect();
            names.sort();
            for n in names {
                if let Ok(id) = identify_for(e, &drop.join(n), goos) {
                    return Some(id);
                }
            }
        }
    }
    if goos != crate::catalog::go_os() {
        return None;
    }
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).ok().filter(|h| !h.is_empty());
    for p in man.look.get(crate::catalog::go_os()).into_iter().flatten() {
        let mut p = expand_env(p);
        if let (Some(rest), Some(home)) = (p.strip_prefix("~/"), &home) {
            p = Path::new(home).join(rest).to_string_lossy().into_owned();
        }
        for m in glob(&p) {
            if let Ok(id) = identify_for(e, &m, goos) {
                return Some(id);
            }
        }
    }
    None
}

impl Installer {
    /// Records an emulator the administrator installed, as it was identified.
    pub fn register_manual(&self, e: &Emulator, id: &Identified) -> Result<Installed> {
        if e.manual.is_none() {
            return Err(Error::Manual);
        }
        let _g = self.lock_state();
        let mut st = self.read_state()?;
        if let Some(prev) = st.get(&e.id)
            && prev.source != SOURCE_MANUAL
        {
            return Err(Error::msg(format!("{} is already installed by WittyPlay", e.name)));
        }
        let version = if id.version.is_empty() { "unknown".to_string() } else { id.version.clone() };
        let rec = Installed {
            id: e.id.clone(),
            version,
            dir: id.dir.clone(),
            entry: id.entry.replace('\\', "/"),
            sha256: String::new(),
            source: SOURCE_MANUAL.into(),
            installed_at: now(),
            unverified: false,
        };
        st.insert(e.id.clone(), rec.clone());
        fs::create_dir_all(self.root())?;
        self.write_state(&st)?;
        Ok(rec)
    }

    /// Where an administrator can name their emulators' programs without a page, for a server
    /// with no screen or in a container: `{"ryujinx": "/opt/ryujinx/Ryujinx"}`. It's read when the
    /// module starts.
    pub fn manual_file(&self) -> PathBuf {
        self.root().join("manual.json")
    }

    /// Registers what the manual file names, and says what it couldn't.
    pub fn load_manual_file(&self, goos: &str) -> Vec<Error> {
        let b = match fs::read(self.manual_file()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => return vec![e.into()],
        };
        let want: BTreeMap<String, String> = match serde_json::from_slice(&b) {
            Ok(w) => w,
            Err(e) => {
                return vec![Error::msg(format!("{} is unreadable: {e}", self.manual_file().display()))];
            }
        };
        let mut errs = Vec::new();
        for (name, p) in want {
            let Some(e) = find(&name).filter(|e| e.manual.is_some()) else {
                errs.push(Error::msg(format!("{name}: no emulator by that name is added by hand")));
                continue;
            };
            let id = match identify_for(&e, Path::new(&p), goos) {
                Ok(id) => id,
                Err(err) => {
                    errs.push(Error::msg(format!("{name}: {err}")));
                    continue;
                }
            };
            if let Err(err) = self.register_manual(&e, &id) {
                errs.push(Error::msg(format!("{name}: {err}")));
            }
        }
        errs
    }
}

pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
