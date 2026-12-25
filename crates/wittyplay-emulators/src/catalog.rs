// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The list of standalone emulators WittyPlay knows, and what installs one.
//! A standalone emulator is a desktop program, not a libretro core: PCSX2, Dolphin, RPCS3 and the
//! like. It never runs in the module's own process or the game runner. It runs in a container,
//! and only when an administrator has turned the Docker backend on.
//!
//! The list is built in. Each download is pinned to a SHA-256, and an entry whose hash nobody has
//! checked yet says "TODO" and is refused at install time. Nothing here ever downloads a BIOS,
//! firmware, keys or games: the person running the server brings those.

use std::collections::HashSet;
use std::sync::{LazyLock, OnceLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use url::Url;

use crate::error::{Error, Result};
use crate::manual::Manual;
use crate::settings::{Setting, check_settings};
use crate::util::{is_local, path_match};

/// What a hash or a digest says when nobody has checked the file yet.
pub const PLACEHOLDER: &str = "TODO";

/// A program shown on an X display.
pub const DISPLAY_X11: &str = "x11";
/// A program shown on a Wayland display.
pub const DISPLAY_WAYLAND: &str = "wayland";
/// A program with no display of its own.
pub const DISPLAY_HEADLESS: &str = "headless";

/// FFmpeg inside the container captures the display and the sound and sends RTP to WittyPlay,
/// which hands it to the same WebRTC session a libretro game has.
pub const STREAM_PIPE: &str = "pipe";
/// The container's KasmVNC, reached only through WittyPlay's authenticated proxy. The fallback,
/// for a program whose setup needs a desktop: a mouse, its own menus.
pub const STREAM_KASMVNC: &str = "kasmvnc";

/// A zip archive.
pub const ARCHIVE_ZIP: &str = "zip";
/// A gzipped tar archive.
pub const ARCHIVE_TAR_GZ: &str = "tar.gz";
/// An xz-compressed tar archive.
pub const ARCHIVE_TAR_XZ: &str = "tar.xz";
/// A single AppImage file.
pub const ARCHIVE_APPIMAGE: &str = "appimage";
/// A 7z archive.
pub const ARCHIVE_7Z: &str = "7z";
/// A Mac disk image, opened read-only with the Mac's own hdiutil and copied out under the same
/// rules as any archive. Only a Mac has one.
pub const ARCHIVE_DMG: &str = "dmg";

/// A Mac build that runs natively on both kinds of processor.
pub const ARCH_UNIVERSAL: &str = "universal";

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}
fn is_zero_i32(n: &i32) -> bool {
    *n == 0
}
fn is_false(b: &bool) -> bool {
    !*b
}

/// One download of an emulator, for one platform.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    /// The operating system: `linux`, `darwin`, `windows`, `freebsd`.
    #[serde(default)]
    pub os: String,
    /// The processor: `amd64`, `arm64` or `universal`.
    #[serde(default)]
    pub arch: String,
    /// Where it is.
    #[serde(default)]
    pub url: String,
    /// Its SHA-256 in lowercase hex, or [`PLACEHOLDER`].
    #[serde(default)]
    pub sha256: String,
    /// The file's size in bytes, when the list knows it. A download of any other size is refused
    /// before it is hashed.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub size: i64,
    /// The archive kind.
    #[serde(default)]
    pub archive: String,
    /// The program to run, inside what the archive unpacks to.
    #[serde(default)]
    pub entry: String,
    /// The command line on this platform, without the program, when it differs from the
    /// emulator's own: `{game}` is the game's file, `{config}` the folder its settings files are
    /// in, `{bios}` the BIOS folder and `{settings}` where the settings' own arguments go.
    /// Without `{game}` the game goes last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Where, inside the person's own folder for this emulator, this build keeps the files its
    /// settings name: `config` when empty.
    #[serde(default, rename = "configDir", skip_serializing_if = "String::is_empty")]
    pub config_dir: String,
    /// This build keeps its settings and data beside its own program, whatever it's told, so
    /// each person gets a copy of it in their own folder to run (RPCS3 on Windows).
    #[serde(default, skip_serializing_if = "is_false")]
    pub portable: bool,
    /// An Intel-only Mac build, which an Apple silicon Mac runs through Rosetta 2.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rosetta: bool,
}

impl Artifact {
    /// Where this build's settings files are, inside the person's own folder.
    pub fn settings_dir(&self) -> &str {
        if self.config_dir.is_empty() { "config" } else { &self.config_dir }
    }

    /// Says nobody has checked this file's hash.
    pub fn placeholder(&self) -> bool {
        self.sha256 == PLACEHOLDER
    }
}

/// The container image an emulator runs in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Image {
    /// The reference, `registry/name:tag`.
    #[serde(default, rename = "ref")]
    pub ref_: String,
    /// `sha256:...`, or [`PLACEHOLDER`].
    #[serde(default)]
    pub digest: String,
}

impl Image {
    /// The reference with its digest, which is what gets pulled, or `""` when there's no digest
    /// to pin to yet.
    pub fn pinned(&self) -> String {
        if self.digest.is_empty() || self.digest == PLACEHOLDER {
            return String::new();
        }
        let r = match self.ref_.find('@') {
            Some(at) => &self.ref_[..at],
            None => &self.ref_,
        };
        format!("{r}@{}", self.digest)
    }
}

/// The least an emulator needs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Requires {
    /// Memory in megabytes.
    #[serde(default, rename = "memoryMB", skip_serializing_if = "is_zero_i64")]
    pub memory_mb: i64,
    /// Processors.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub cpus: f64,
    /// Unplayably slow without a graphics card passed through.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gpu: bool,
}

fn is_zero_f64(n: &f64) -> bool {
    *n == 0.0
}

impl Requires {
    fn is_zero(&self) -> bool {
        self.memory_mb == 0 && self.cpus == 0.0 && !self.gpu
    }
}

/// Firmware an emulator looks for. WittyPlay never downloads one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BiosFile {
    /// The file's name; may hold `*` and `?`.
    #[serde(default)]
    pub name: String,
    /// A note to show beside it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// One file or folder from the BIOS folder, and where it goes in the person's own folder for the
/// emulator.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// In the BIOS folder: a file, or a folder whose contents are copied.
    #[serde(default)]
    pub from: String,
    /// Relative to the person's own folder for the emulator.
    #[serde(default)]
    pub to: String,
    /// A note.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// One standalone emulator.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Emulator {
    /// Its id.
    #[serde(default)]
    pub id: String,
    /// Its name.
    #[serde(default)]
    pub name: String,
    /// The consoles it plays, by WittyPlay's ids.
    #[serde(default)]
    pub systems: Vec<String>,
    /// Its licence.
    #[serde(default)]
    pub license: String,
    /// Where the licence's text is, for the page that shows it before an install.
    #[serde(default, rename = "licenseUrl", skip_serializing_if = "String::is_empty")]
    pub license_url: String,
    /// Its project's page.
    #[serde(default)]
    pub upstream: String,
    /// The version the list pins.
    #[serde(default)]
    pub version: String,
    /// The least a machine needs to run it at all.
    #[serde(default, skip_serializing_if = "Requires::is_zero")]
    pub requires: Requires,
    /// How many controllers it takes; 0 means one.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub players: i32,
    /// The firmware it looks for in the person's BIOS folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bios: Vec<BiosFile>,
    /// What a page offers for this emulator, and how each is given to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
    /// Its licence forbids commercial use. WittyPlay never offers those for download.
    #[serde(default, rename = "nonCommercial", skip_serializing_if = "is_false")]
    pub non_commercial: bool,
    /// Its own authors call it early work. Pages say so beside it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub experimental: bool,
    /// Its downloads.
    #[serde(default)]
    pub artifacts: Vec<Artifact>,
    /// How its picture is shown.
    #[serde(default)]
    pub display: String,
    /// How its picture reaches a browser.
    #[serde(default)]
    pub stream: String,
    /// Come before the game's path on the program's command line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// It won't start a game without firmware of the person's own.
    #[serde(default, rename = "needsBios", skip_serializing_if = "is_false")]
    pub needs_bios: bool,
    /// Its container image.
    #[serde(default)]
    pub image: Image,
    /// Firmware files the emulator writes to (xemu's hard disk image): each is copied from the
    /// BIOS folder into the person's own folder the first time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seed: Vec<String>,
    /// Firmware and keys the emulator looks for inside its own data folder rather than in a BIOS
    /// folder: each is copied there from the server's BIOS folder before a start, when the owner
    /// has put it there. Nothing is ever fetched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub place: Vec<Placement>,
    /// Never downloaded; an administrator installs it and adds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual: Option<Manual>,
    /// An administrator's own program, never in the built-in list.
    #[serde(default, skip_serializing_if = "is_false")]
    pub own: bool,
    /// The emulator in the list an own program is a build of, whose settings it takes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub like: String,
}

impl Emulator {
    /// The id whose settings and controller set-up apply: an own program's `like`, or its own.
    pub fn base(&self) -> &str {
        if self.own && !self.like.is_empty() { &self.like } else { &self.id }
    }

    /// Returns the artifact for a platform, or `None`. A Mac build for both processors fits
    /// either; an Intel-only one fits Apple silicon through Rosetta 2, when there's nothing
    /// native.
    pub fn for_platform(&self, goos: &str, goarch: &str) -> Option<&Artifact> {
        if let Some(a) = self.artifacts.iter().find(|a| a.os == goos && a.arch == goarch) {
            return Some(a);
        }
        if let Some(a) = self.artifacts.iter().find(|a| a.os == goos && goos == "darwin" && a.arch == ARCH_UNIVERSAL) {
            return Some(a);
        }
        self.artifacts.iter().find(|a| goos == "darwin" && goarch == "arm64" && a.os == "darwin" && a.arch == "amd64" && a.rosetta)
    }

    /// Returns the artifact for this machine, or `None`.
    pub fn here(&self) -> Option<&Artifact> {
        self.for_platform(go_os(), go_arch())
    }

    /// Says whether an emulator plays a console's games, by the console's id.
    pub fn plays(&self, console: &str) -> bool {
        if console.is_empty() {
            return false;
        }
        self.systems.iter().any(|s| s == console)
            || self.systems.iter().any(|s| s == console.strip_prefix(CUSTOM_PREFIX).unwrap_or(console))
    }
}

/// The platform's operating system as the emulator list names it: `darwin` for macOS.
pub fn go_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

/// The platform's processor as the emulator list names it: `amd64`, `arm64`.
pub fn go_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        "arm" => "arm",
        other => other,
    }
}

/// Starts the id of a console an administrator added themselves (WittyPlay's custom consoles). An
/// emulator plays one named for a console it lists (`custom-dc` for `dc`).
pub const CUSTOM_PREFIX: &str = "custom-";

/// The whole list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// The list's schema number.
    #[serde(default)]
    pub schema: i64,
    /// A note.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The emulators.
    #[serde(default)]
    pub emulators: Vec<Emulator>,
}

static MANIFEST_JSON: &str = include_str!("../data/manifest.json");
static BUILTIN: OnceLock<std::result::Result<Manifest, String>> = OnceLock::new();

/// The list that comes with this version. A test holds it valid, so an error here is a build that
/// shouldn't have been released.
pub fn builtin() -> Result<&'static Manifest> {
    BUILTIN.get_or_init(|| parse(MANIFEST_JSON.as_bytes()).map_err(|e| e.to_string())).as_ref().map_err(|e| Error::msg(e.clone()))
}

/// Returns an emulator from the built-in list, or an administrator's own program, or `None`.
pub fn find(id: &str) -> Option<Emulator> {
    if id.starts_with(crate::own::OWN_PREFIX) {
        return crate::own::find_own(id);
    }
    find_builtin(id)
}

pub(crate) fn find_builtin(id: &str) -> Option<Emulator> {
    builtin().ok()?.emulators.iter().find(|e| e.id == id).cloned()
}

/// Lists the emulators that can play a console.
pub fn for_system(system: &str) -> Vec<Emulator> {
    let Ok(m) = builtin() else { return Vec::new() };
    let mut out: Vec<Emulator> = m.emulators.iter().filter(|e| e.plays(system)).cloned().collect();
    out.extend(crate::own::own_for(system));
    out
}

/// Keys the list may hold, by the kind of thing they're in: what a strict read refuses beyond.
fn known_keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "manifest" => &["schema", "note", "emulators"],
        "emulator" => &[
            "id",
            "name",
            "systems",
            "license",
            "licenseUrl",
            "upstream",
            "version",
            "requires",
            "players",
            "bios",
            "settings",
            "nonCommercial",
            "experimental",
            "artifacts",
            "display",
            "stream",
            "args",
            "needsBios",
            "image",
            "seed",
            "place",
            "manual",
            "own",
            "like",
        ],
        "artifact" => &["os", "arch", "url", "sha256", "size", "archive", "entry", "args", "configDir", "portable", "rosetta"],
        "image" => &["ref", "digest"],
        "requires" => &["memoryMB", "cpus", "gpu"],
        "bios" => &["name", "note"],
        "placement" => &["from", "to", "note"],
        "manual" => {
            &["download", "programs", "bundleIds", "look", "versionFrom", "notes", "beside", "args", "configDir", "portable", "place"]
        }
        "setting" => &[
            "key", "kind", "label", "help", "default", "min", "max", "step", "choices", "scope", "mapOf", "mapKeys", "fixed", "apply",
            "group", "advanced",
        ],
        "choice" => &["value", "label"],
        "apply" => &["ini", "file", "env", "args"],
        "ini" => &["file", "section", "key", "values"],
        "file" => &["file", "format", "path", "values", "type"],
        _ => &[],
    }
}

fn strict(v: &Json, kind: &str) -> std::result::Result<(), String> {
    let Json::Object(m) = v else { return Ok(()) };
    for k in m.keys() {
        if !known_keys(kind).contains(&k.as_str()) {
            return Err(format!("json: unknown field {k:?}"));
        }
    }
    let each = |key: &str, kind: &str| -> std::result::Result<(), String> {
        if let Some(Json::Array(a)) = m.get(key) {
            for x in a {
                strict(x, kind)?;
            }
        }
        Ok(())
    };
    let one = |key: &str, kind: &str| -> std::result::Result<(), String> {
        match m.get(key) {
            Some(x) => strict(x, kind),
            None => Ok(()),
        }
    };
    match kind {
        "manifest" => each("emulators", "emulator")?,
        "emulator" => {
            each("bios", "bios")?;
            each("settings", "setting")?;
            each("artifacts", "artifact")?;
            each("place", "placement")?;
            one("requires", "requires")?;
            one("image", "image")?;
            one("manual", "manual")?;
        }
        "manual" => {
            if let Some(Json::Object(p)) = m.get("place") {
                for list in p.values() {
                    if let Json::Array(a) = list {
                        for x in a {
                            strict(x, "placement")?;
                        }
                    }
                }
            }
        }
        "setting" => {
            each("choices", "choice")?;
            each("mapKeys", "choice")?;
            one("apply", "apply")?;
        }
        "apply" => {
            one("ini", "ini")?;
            one("file", "file")?;
        }
        _ => {}
    }
    Ok(())
}

/// Reads a manifest and checks it.
pub fn parse(b: &[u8]) -> Result<Manifest> {
    let unreadable = |e: String| Error::msg(format!("the emulator list is unreadable: {e}"));
    let v: Json = serde_json::from_slice(b).map_err(|e| unreadable(e.to_string()))?;
    strict(&v, "manifest").map_err(unreadable)?;
    let m: Manifest = serde_json::from_value(v).map_err(|e| unreadable(e.to_string()))?;
    m.validate()?;
    Ok(m)
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("a fixed pattern")
}

/// Plain emulator ids and versions, hashes, digests and image references.
pub(crate) static VALID_ID: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z0-9][a-z0-9_-]{0,63}$"));
pub(crate) static VALID_VERSION: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9][A-Za-z0-9._+-]{0,63}$"));
pub(crate) static VALID_HASH: LazyLock<Regex> = LazyLock::new(|| re(r"^[0-9a-f]{64}$"));
static VALID_DIGEST: LazyLock<Regex> = LazyLock::new(|| re(r"^sha256:[0-9a-f]{64}$"));
static VALID_IMAGE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[a-z0-9]+([._-][a-z0-9]+)*(:[0-9]+)?(/[a-z0-9]+([._-][a-z0-9]+)*)+(:[A-Za-z0-9_][A-Za-z0-9._-]{0,127})?$"));

fn https_with_host(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| !h.is_empty()))
}

impl Manifest {
    /// Checks every entry: names, platforms, hosts, hashes and digests. A hash or digest may be
    /// [`PLACEHOLDER`], and nothing else that isn't one.
    pub fn validate(&self) -> Result<()> {
        if self.schema != 1 {
            return Err(Error::msg(format!("the emulator list is schema {}; this version reads 1", self.schema)));
        }
        let mut seen = HashSet::new();
        for e in &self.emulators {
            let bad = |m: String| Error::msg(format!("emulator {:?}: {}", e.id, m));
            if !VALID_ID.is_match(&e.id) {
                return Err(bad("the id isn't a plain name".into()));
            }
            if !seen.insert(e.id.clone()) {
                return Err(bad("listed twice".into()));
            }
            if e.name.is_empty() || e.license.is_empty() || e.systems.is_empty() {
                return Err(bad("needs a name, a license and at least one console".into()));
            }
            if e.version != PLACEHOLDER && !VALID_VERSION.is_match(&e.version) {
                return Err(bad(format!("the version {:?} can't be a folder name", e.version)));
            }
            if !https_with_host(&e.upstream) {
                return Err(bad("the upstream address must be https".into()));
            }
            if ![DISPLAY_X11, DISPLAY_WAYLAND, DISPLAY_HEADLESS].contains(&e.display.as_str()) {
                return Err(bad(format!("display {:?} is none of x11, wayland or headless", e.display)));
            }
            if ![STREAM_PIPE, STREAM_KASMVNC].contains(&e.stream.as_str()) {
                return Err(bad(format!("stream {:?} is neither pipe nor kasmvnc", e.stream)));
            }
            if e.stream == STREAM_KASMVNC && e.display != DISPLAY_X11 {
                return Err(bad("KasmVNC shows an X display, so it needs display x11".into()));
            }
            if !VALID_IMAGE.is_match(&e.image.ref_) || e.image.ref_.contains('@') {
                return Err(bad(format!("the image reference {:?} isn't a plain registry/name:tag", e.image.ref_)));
            }
            if e.image.digest != PLACEHOLDER && !VALID_DIGEST.is_match(&e.image.digest) {
                return Err(bad(format!("the image digest must be sha256:<64 hex> or {PLACEHOLDER}")));
            }
            if !e.license_url.is_empty() && !https_with_host(&e.license_url) {
                return Err(bad("the license address must be https".into()));
            }
            if e.players < 0 || e.players > 4 || e.requires.memory_mb < 0 || e.requires.cpus < 0.0 {
                return Err(bad("players is 0 to 4, and requirements can't be negative".into()));
            }
            for b in &e.bios {
                if b.name.is_empty() || b.name.contains(['/', '\\']) {
                    return Err(bad(format!("a BIOS file is named by its name alone: {:?}", b.name)));
                }
            }
            check_settings(&e.settings).map_err(bad)?;
            if let Some(man) = &e.manual {
                if !e.artifacts.is_empty() {
                    return Err(bad("an emulator added by hand has no downloads".into()));
                }
                if man.programs.is_empty() || man.download.is_empty() {
                    return Err(bad("an emulator added by hand needs its program's names and its project's page".into()));
                }
                for (goos, pats) in &man.programs {
                    for pat in pats {
                        if path_match(pat, "").is_err() || pat.contains(['/', '\\']) || pat.is_empty() {
                            return Err(bad(format!("the program name {pat:?} for {goos} isn't a file name")));
                        }
                    }
                }
            }
            let mut places: Vec<&Placement> = e.place.iter().collect();
            if let Some(man) = &e.manual {
                for list in man.place.values() {
                    places.extend(list.iter());
                }
            }
            for p in places {
                if p.from.is_empty() || p.to.is_empty() || !is_local(&p.from) || !is_local(&p.to) {
                    return Err(bad(format!("a firmware placement {:?} -> {:?} isn't inside its folders", p.from, p.to)));
                }
            }
            for f in &e.seed {
                if f.is_empty() || !is_local(f) || f.contains(['/', '\\']) {
                    return Err(bad(format!("the firmware file {f:?} to copy isn't a plain name")));
                }
            }
            let mut plat = HashSet::new();
            for a in &e.artifacts {
                if a.os.is_empty() || a.arch.is_empty() {
                    return Err(bad("an artifact without a platform".into()));
                }
                if !plat.insert(format!("{}/{}", a.os, a.arch)) {
                    return Err(bad(format!("two artifacts for {}/{}", a.os, a.arch)));
                }
                check_url(&a.url, &default_hosts()).map_err(|e| bad(e.to_string()))?;
                if a.sha256 != PLACEHOLDER && !VALID_HASH.is_match(&a.sha256) {
                    return Err(bad(format!("the sha256 for {}/{} must be 64 lowercase hex or {PLACEHOLDER}", a.os, a.arch)));
                }
                if a.size < 0 {
                    return Err(bad(format!("a negative size for {}/{}", a.os, a.arch)));
                }
                if ![ARCHIVE_ZIP, ARCHIVE_TAR_GZ, ARCHIVE_TAR_XZ, ARCHIVE_APPIMAGE, ARCHIVE_7Z, ARCHIVE_DMG].contains(&a.archive.as_str()) {
                    return Err(bad(format!("archive {:?} isn't one this reads", a.archive)));
                }
                if !is_local(&a.entry) {
                    return Err(bad(format!("the entry {:?} isn't inside what it unpacks to", a.entry)));
                }
                if !a.config_dir.is_empty() && !is_local(&a.config_dir) {
                    return Err(bad(format!("the settings folder {:?} isn't inside the person's own", a.config_dir)));
                }
                if a.archive == ARCHIVE_DMG && a.os != "darwin" {
                    return Err(bad("a disk image is only for a Mac".into()));
                }
                if a.args.iter().any(|arg| arg.contains(['\0', '\n'])) {
                    return Err(bad("an argument with a line break".into()));
                }
            }
        }
        Ok(())
    }

    /// Lists what in the list still says TODO, for a report.
    pub fn placeholders(&self) -> Vec<String> {
        let mut out = Vec::new();
        for e in &self.emulators {
            if e.version == PLACEHOLDER {
                out.push(format!("{}: version", e.id));
            }
            if e.image.digest == PLACEHOLDER {
                out.push(format!("{}: image digest", e.id));
            }
            for a in &e.artifacts {
                if a.placeholder() {
                    out.push(format!("{}: sha256 for {}/{}", e.id, a.os, a.arch));
                }
            }
        }
        out
    }
}

/// Where an emulator may be downloaded from: GitHub's release assets, and the projects' own
/// sites. A redirect anywhere else is refused, as cores' downloads are.
pub const DEFAULT_HOSTS: [&str; 11] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "pcsx2.net",
    "dl.dolphin-emu.org",
    "www.duckstation.org",
    "www.ppsspp.org",
    "xemu.app",
    "cemu.info",
    "rpcs3.net",
    "melonds.kuribo64.net",
];

/// [`DEFAULT_HOSTS`] as an owned list.
pub fn default_hosts() -> Vec<String> {
    DEFAULT_HOSTS.iter().map(|s| s.to_string()).collect()
}

/// An address as it may be logged or shown: no login, no query, no fragment. What can't be parsed
/// is left out altogether.
pub fn safe_url(raw: &str) -> String {
    let Ok(mut u) = Url::parse(raw) else { return "(an address that can't be read)".to_string() };
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.set_query(None);
    u.set_fragment(None);
    u.to_string()
}

/// An address's host alone, for a log.
pub fn url_host(raw: &str) -> String {
    Url::parse(raw).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// Takes the login and query out of the address in an error's text, which may quote the whole
/// address it was asked for.
pub fn clean_url_error(msg: &str, raw: &str) -> String {
    if raw.is_empty() { msg.to_string() } else { msg.replace(raw, &safe_url(raw)) }
}

/// Says whether an address may be fetched: https, no credentials, on a host listed. What it says
/// never repeats a login or a query.
pub fn check_url(raw: &str, hosts: &[String]) -> Result<()> {
    let u = Url::parse(raw).map_err(|e| Error::msg(format!("a bad download address: {e}")))?;
    if u.scheme() != "https" {
        return Err(Error::msg(format!("the download address {:?} isn't https", safe_url(raw))));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(Error::msg(format!("the download address {:?} carries credentials", safe_url(raw))));
    }
    let host = u.host_str().unwrap_or("").to_lowercase();
    if !hosts.contains(&host) {
        return Err(Error::Host(host));
    }
    Ok(())
}
