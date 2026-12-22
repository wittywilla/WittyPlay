// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where a game runs, and what an administrator sets for it.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::spec::{clean_slash, valid_emu_id};
use crate::{
    DEFAULT_CPUS, DEFAULT_IDLE, DEFAULT_LIFETIME, DEFAULT_MAX_CONTAINERS, DEFAULT_MEMORY_MB, DEFAULT_PIDS, Error, GPU, Lifecycle, Limits,
    Runtime, pinned,
};

/// Where a game runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Backend {
    /// The game runner in its own sandboxed process. The default, and the only one for libretro cores.
    Process,
    /// A standalone emulator in a container, captured by FFmpeg inside it and relayed into the same WebRTC
    /// session a libretro game has.
    DockerWebRTC,
    /// A standalone emulator in a container, shown through its KasmVNC, reached only through WittyPlay's
    /// authenticated proxy. The fallback.
    DockerKasmVNC,
    /// A standalone emulator in the sandbox without Docker (`wittyplay-local`), streamed the way
    /// [`Backend::DockerWebRTC`] is. It's what a game gets when `docker.runtime` is `local`; nobody picks it per
    /// emulator.
    LocalWebRTC,
    /// A standalone emulator on this machine's own desktop, in the system's own sandbox
    /// (`wittyplay-hostsandbox`), captured and streamed the way [`Backend::DockerWebRTC`] is. It's what a game
    /// gets when `docker.runtime` is `host`: a Mac or a Windows server.
    HostWebRTC,
    /// A word that names none of the above (from a request, to be refused by [`Settings::clean`]).
    Unknown(String),
}

impl Backend {
    /// The backend's name, as it's written in settings.
    pub fn as_str(&self) -> &str {
        match self {
            Backend::Process => "process",
            Backend::DockerWebRTC => "docker+webrtc",
            Backend::DockerKasmVNC => "docker+kasmvnc",
            Backend::LocalWebRTC => "local+webrtc",
            Backend::HostWebRTC => "host+webrtc",
            Backend::Unknown(s) => s,
        }
    }
}

impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<String> for Backend {
    fn from(s: String) -> Self {
        match s.as_str() {
            "process" => Backend::Process,
            "docker+webrtc" => Backend::DockerWebRTC,
            "docker+kasmvnc" => Backend::DockerKasmVNC,
            "local+webrtc" => Backend::LocalWebRTC,
            "host+webrtc" => Backend::HostWebRTC,
            _ => Backend::Unknown(s),
        }
    }
}

impl From<Backend> for String {
    fn from(b: Backend) -> Self {
        b.as_str().to_string()
    }
}

impl Serialize for Backend {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Backend {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Backend::from(String::deserialize(d)?))
    }
}

/// Every backend, for a settings page.
pub const BACKENDS: [Backend; 5] =
    [Backend::Process, Backend::DockerWebRTC, Backend::DockerKasmVNC, Backend::LocalWebRTC, Backend::HostWebRTC];

/// A Docker (or Podman) daemon.
pub const RUNTIME_DOCKER: &str = "docker";
/// A display of its own on this machine: bubblewrap on Linux, limits only on FreeBSD.
pub const RUNTIME_LOCAL: &str = "local";
/// This machine's own desktop and sandbox: macOS and Windows.
pub const RUNTIME_HOST: &str = "host";

/// This operating system's name (`darwin`, `windows`, `linux`, `freebsd`), which settings and the
/// per-system choices use.
pub fn go_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

/// What a new server starts with: this machine's own sandbox where there is one that needs no daemon, Docker on
/// Linux (whose own sandbox needs bubblewrap installed). `goos` is the system, as [`go_os`] names it.
pub fn default_runtime(goos: &str) -> &'static str {
    match goos {
        "darwin" | "windows" => RUNTIME_HOST,
        "freebsd" => RUNTIME_LOCAL,
        _ => RUNTIME_DOCKER,
    }
}

/// One value a setting may take, and what a page calls it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// The value.
    pub value: String,
    /// What a page calls it.
    pub label: String,
}

fn ch(value: &str, label: &str) -> Choice {
    Choice { value: value.into(), label: label.into() }
}

/// The runtimes a server on `goos` can use, for its settings page.
pub fn runtime_choices(goos: &str) -> Vec<Choice> {
    let mut out = vec![ch(RUNTIME_DOCKER, "Docker or Podman containers")];
    match goos {
        "linux" => out.push(ch(RUNTIME_LOCAL, "This machine's own sandbox (bubblewrap and a display of its own)")),
        "freebsd" => {
            out.push(ch(RUNTIME_LOCAL, "This machine, with a display of its own (limits only: FreeBSD has no sandbox WittyPlay can use)"))
        }
        "darwin" => out.push(ch(RUNTIME_HOST, "This Mac (sandbox-exec; needs Screen Recording and Accessibility permission)")),
        "windows" => out.push(ch(RUNTIME_HOST, "This PC (a job object at low integrity; needs a signed-in desktop)")),
        _ => {}
    }
    out
}

/// What an administrator sets for the Docker backend. Docker is off until `enabled` is set, and with it off
/// nothing here runs and nothing reaches the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Whether standalone emulators run at all.
    #[serde(rename = "docker.enabled")]
    pub enabled: bool,
    /// What runs the emulators: `docker` (the default), `local` or `host`.
    #[serde(rename = "docker.runtime", skip_serializing_if = "String::is_empty")]
    pub runtime: String,
    /// A backend for an emulator, by its id, over what the list says.
    #[serde(rename = "docker.backend", skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, Backend>,
    /// The name of WittyPlay's own Docker network.
    #[serde(rename = "docker.network", skip_serializing_if = "String::is_empty")]
    pub network: String,
    /// Makes that network internal: no way out to the internet. Set it where the module can reach the
    /// containers' addresses directly (Linux without Docker Desktop).
    #[serde(rename = "docker.internal", skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    /// Publishes the stream ports on 127.0.0.1 instead, for Docker Desktop.
    #[serde(rename = "docker.publishLoopback", skip_serializing_if = "std::ops::Not::not")]
    pub publish_loopback: bool,
    /// Containers at once.
    #[serde(rename = "docker.maxContainers", skip_serializing_if = "is_zero_i64")]
    pub max_containers: i64,
    /// Memory for each, in MB.
    #[serde(rename = "docker.memoryMB", skip_serializing_if = "is_zero_i64")]
    pub memory_mb: i64,
    /// Processors for each.
    #[serde(rename = "docker.cpus", skip_serializing_if = "is_zero_f64")]
    pub cpus: f64,
    /// Processes for each.
    #[serde(rename = "docker.pids", skip_serializing_if = "is_zero_i64")]
    pub pids: i64,
    /// Stop after no input for this many minutes.
    #[serde(rename = "docker.idleMinutes", skip_serializing_if = "is_zero_i64")]
    pub idle_minutes: i64,
    /// The longest session, in hours.
    #[serde(rename = "docker.maxHours", skip_serializing_if = "is_zero_i64")]
    pub max_hours: i64,
    /// Graphics passthrough.
    #[serde(rename = "docker.gpu")]
    pub gpu: GPU,
    /// An image an administrator built (docker/images), by emulator id, over the list's. Each must be pinned to
    /// a digest.
    #[serde(rename = "docker.images", skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<String, String>,
    /// Turns this module's own paths into the Docker host's, for a server that runs in a container itself: the
    /// daemon finds a folder to mount on its host, where the server's `/config` is wherever its volume is.
    /// Folder as the server sees it -> the same folder on the host:
    /// `{"/config": "/srv/wms/config", "/media": "/volume1/media"}`.
    #[serde(rename = "docker.hostPaths", skip_serializing_if = "BTreeMap::is_empty")]
    pub host_paths: BTreeMap<String, String>,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

impl Default for Settings {
    /// Off.
    fn default() -> Self {
        Settings {
            enabled: false,
            runtime: default_runtime(go_os()).to_string(),
            overrides: BTreeMap::new(),
            network: "wittyplay".into(),
            internal: false,
            publish_loopback: false,
            max_containers: 0,
            memory_mb: 0,
            cpus: 0.0,
            pids: 0,
            idle_minutes: 0,
            max_hours: 0,
            gpu: GPU::default(),
            images: BTreeMap::new(),
            host_paths: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// A folder of this module's as the Docker host sees it: the longest match of `host_paths`, or the path
    /// itself.
    pub fn host_path(&self, p: &str) -> String {
        let mut best = "";
        for from in self.host_paths.keys() {
            let trimmed = from.strip_suffix('/').unwrap_or(from);
            if (p == from || p.strip_prefix(trimmed).is_some_and(|r| r.starts_with('/'))) && from.len() > best.len() {
                best = from;
            }
        }
        if best.is_empty() {
            return p.to_string();
        }
        let trimmed = best.strip_suffix('/').unwrap_or(best);
        let rest = p.strip_prefix(trimmed).unwrap_or(p);
        clean_slash(&format!("{}/{}", self.host_paths[best], rest))
    }

    /// Checks settings that came from a request and fills in what was left out.
    pub fn clean(mut self) -> Result<Settings, Error> {
        let bad = |s: String| Err(Error::Message(s));
        if self.network.is_empty() {
            self.network = "wittyplay".into();
        }
        if self.runtime.is_empty() {
            self.runtime = default_runtime(go_os()).to_string();
        }
        if self.runtime != RUNTIME_DOCKER && self.runtime != RUNTIME_LOCAL && self.runtime != RUNTIME_HOST {
            return bad(format!("runtime {:?} is none of docker, local and host", self.runtime));
        }
        if self.network.contains(['/', ':', '@', ' '])
            || self.network == "host"
            || self.network == "bridge"
            || self.network == "none"
            || self.network.len() > 64
        {
            return bad(format!("network {:?} can't be WittyPlay's own", self.network));
        }
        for (id, b) in &self.overrides {
            if !valid_emu_id(id) {
                return bad(format!("bad emulator id {id:?}"));
            }
            if !matches!(b, Backend::Process | Backend::DockerWebRTC | Backend::DockerKasmVNC) {
                return bad(format!("backend {:?} is none an emulator can be given", b.as_str()));
            }
        }
        for (id, reference) in &self.images {
            if !valid_emu_id(id) {
                return bad(format!("bad emulator id {id:?}"));
            }
            if !pinned(reference) {
                return Err(Error::NotPinned.context(format!("the image for {id}")));
            }
        }
        self.host_paths.retain(|_, to| !to.is_empty());
        for (from, to) in &self.host_paths {
            if !from.starts_with('/')
                || !to.starts_with('/')
                || clean_slash(from) != *from
                || clean_slash(to) != *to
                || from == "/"
                || from.len() > 512
                || to.len() > 512
            {
                return bad(format!("the folders {from:?} and {to:?} must each be a full, clean path"));
            }
        }
        if self.max_containers < 0 || self.max_containers > 32 {
            return bad("between 0 and 32 containers".into());
        }
        if self.memory_mb < 0 || self.memory_mb > 64 << 10 {
            return bad("memory: up to 64 GiB".into());
        }
        if self.cpus < 0.0 || self.cpus > 64.0 {
            return bad("CPUs: up to 64".into());
        }
        if self.pids < 0 || self.pids > 65536 {
            return bad("processes: up to 65536".into());
        }
        if self.idle_minutes < 0 || self.idle_minutes > 1440 || self.max_hours < 0 || self.max_hours > 48 {
            return bad("bad time limits".into());
        }
        Ok(self)
    }

    /// Makes container limits from the settings.
    pub fn limits(&self) -> Limits {
        Limits { memory_mb: self.memory_mb, cpus: self.cpus, pids: self.pids, ..Limits::default() }
    }

    /// Makes the lifecycle these settings describe.
    pub fn lifecycle(&self, rt: Arc<dyn Runtime>) -> Lifecycle {
        let mut l = Lifecycle::new(rt);
        l.max = self.max_containers as usize;
        l.pull = true;
        if self.idle_minutes > 0 {
            l.idle = Duration::from_secs(self.idle_minutes as u64 * 60);
        }
        if self.max_hours > 0 {
            l.max_lifetime = Duration::from_secs(self.max_hours as u64 * 3600);
        }
        l
    }

    /// Reads settings saved by [`Settings::save`]. A file that isn't there is the defaults.
    pub fn load(path: &Path) -> Result<Settings, Error> {
        let b = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(e.into()),
        };
        let s: Settings = serde_json::from_slice(&b).map_err(|e| Error::Message(format!("the Docker settings are unreadable: {e}")))?;
        s.clean()
    }

    /// Writes settings in one step.
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let b = serde_json::to_vec_pretty(self).map_err(|e| Error::Message(e.to_string()))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = std::path::PathBuf::from(tmp);
        write_private(&tmp, &b)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(data)
}

/// Describes one setting, for a settings page to draw. Keys are [`Settings`]' JSON names. It's the same shape
/// an emulator's own settings have, so one form draws both.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    /// The setting's JSON name.
    pub key: String,
    /// `toggle`, `number`, `text`, `choice` or `map`.
    pub kind: String,
    /// What a page calls it.
    pub label: String,
    /// A line of help.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// The default value.
    pub default: serde_json::Value,
    /// The least a number may be.
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub min: f64,
    /// The most a number may be.
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub max: f64,
    /// A number's step.
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub step: f64,
    /// What a choice may take.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// Who may set it. Every setting of the backend is the administrator's.
    pub scope: String,
    /// What each value of a map is.
    #[serde(rename = "mapOf", skip_serializing_if = "String::is_empty")]
    pub map_of: String,
    /// The keys a map may have.
    #[serde(rename = "mapKeys", skip_serializing_if = "Vec::is_empty")]
    pub map_keys: Vec<Choice>,
}

fn field(key: &str, kind: &str, label: &str, default: serde_json::Value) -> Field {
    Field {
        key: key.into(),
        kind: kind.into(),
        label: label.into(),
        help: String::new(),
        default,
        min: 0.0,
        max: 0.0,
        step: 0.0,
        choices: Vec::new(),
        scope: "admin".into(),
        map_of: String::new(),
        map_keys: Vec::new(),
    }
}

/// The settings schema of the Docker backend, in the order a page shows it. `emus` are the emulators the
/// per-emulator maps may name: their ids and names.
pub fn schema(emus: &[Choice]) -> Vec<Field> {
    use serde_json::json;
    let bs = vec![
        ch(Backend::DockerWebRTC.as_str(), "In a container, streamed (WebRTC)"),
        ch(Backend::DockerKasmVNC.as_str(), "In a container, as a desktop (KasmVNC)"),
        ch(Backend::Process.as_str(), "Not offered"),
    ];
    let num = |key: &str, label: &str, default: serde_json::Value, min: f64, max: f64, step: f64| {
        let mut f = field(key, "number", label, default);
        (f.min, f.max, f.step) = (min, max, step);
        f
    };
    let mut f = Vec::new();
    let mut a = field("docker.enabled", "toggle", "Run standalone emulators", json!(false));
    a.help = "Off by default. Libretro cores always run in WittyPlay's own sandbox, whatever this says.".into();
    f.push(a);
    let mut a = field("docker.runtime", "choice", "Where they run", json!(default_runtime(go_os())));
    a.choices = runtime_choices(go_os());
    a.help = "Reaching a Docker daemon that runs as root is as good as being root on this machine. A rootless daemon, Podman, or the local sandbox isn't.".into();
    f.push(a);
    f.push(field("docker.network", "text", "Docker network", json!("wittyplay")));
    let mut a = field("docker.internal", "toggle", "No internet for emulators", json!(false));
    a.help =
        "Makes WittyPlay's network internal. Needs a host that reaches container addresses directly (Linux without Docker Desktop).".into();
    f.push(a);
    f.push(field("docker.publishLoopback", "toggle", "Publish on 127.0.0.1 (Docker Desktop)", json!(false)));
    let mut a = num("docker.maxContainers", "Emulators at once", json!(DEFAULT_MAX_CONTAINERS), 0.0, 32.0, 1.0);
    a.help = "Each person plays one at a time. 0 means 2.".into();
    f.push(a);
    let mut a = num("docker.memoryMB", "Memory for each (MB)", json!(DEFAULT_MEMORY_MB), 0.0, (64 << 10) as f64, 256.0);
    a.help = "0 means 4096. An emulator that needs more than this, or than the machine has, isn't started.".into();
    f.push(a);
    f.push(num("docker.cpus", "Processors for each", json!(DEFAULT_CPUS), 0.0, 64.0, 0.5));
    f.push(num("docker.pids", "Processes for each", json!(DEFAULT_PIDS), 0.0, 65536.0, 1.0));
    f.push(num("docker.idleMinutes", "Stop after no input for (minutes)", json!(DEFAULT_IDLE.as_secs() / 60), 0.0, 1440.0, 1.0));
    f.push(num("docker.maxHours", "Longest session (hours)", json!(DEFAULT_LIFETIME.as_secs() / 3600), 0.0, 48.0, 1.0));
    let mut a = field("docker.gpu", "map", "Graphics card passed through", json!({}));
    a.map_of = "toggle".into();
    a.map_keys = vec![ch("DRI", "Intel and AMD (/dev/dri)"), ch("Nvidia", "NVIDIA (its container toolkit)")];
    a.help = "Off unless you turn it on. A graphics driver is a large thing to hand to a program that reads untrusted files.".into();
    f.push(a);
    let mut a = field("docker.backend", "map", "How each emulator is shown", json!({}));
    a.map_of = "choice".into();
    a.choices = bs;
    a.map_keys = emus.to_vec();
    f.push(a);
    let mut a = field("docker.images", "map", "Your own image for each (pinned by digest)", json!({}));
    a.map_of = "text".into();
    a.map_keys = emus.to_vec();
    a.help = "repo/name:tag@sha256:… as pushed to a registry, or sha256:… for an image built on this machine.".into();
    f.push(a);
    let mut a = field("docker.hostPaths", "map", "This server's folders on the Docker host", json!({}));
    a.map_of = "text".into();
    a.map_keys = vec![ch("/config", "/config (the server's data)"), ch("/media", "/media (your games)")];
    a.help = "Only when WittyMediaServer itself runs in a container: where each of its folders is on the machine Docker runs on, as in your compose file's volumes (/srv/wms/config, /volume1/media). Docker finds what it mounts there.".into();
    f.push(a);
    f
}

/// Picks the backend for a game. A libretro core always runs as a process. A standalone emulator runs in Docker
/// only when Docker is on and reachable; its list entry says which stream, an administrator's override wins, and
/// `process` means it isn't offered here.
///
/// `stream` is the list's `pipe` or `kasmvnc`.
pub fn choose(s: &Settings, docker_up: bool, emulator_id: &str, stream: &str) -> Result<Backend, Error> {
    if emulator_id.is_empty() {
        return Ok(Backend::Process);
    }
    if !s.enabled {
        return Err(Error::msg("standalone emulators are off; an administrator can turn them on in Settings, Standalone emulators"));
    }
    if !docker_up {
        return Err(Error::Unavailable);
    }
    let mut b = if stream == "kasmvnc" { Backend::DockerKasmVNC } else { Backend::DockerWebRTC };
    if let Some(o) = s.overrides.get(emulator_id) {
        b = o.clone();
    }
    if s.runtime == RUNTIME_LOCAL && b != Backend::Process {
        b = Backend::LocalWebRTC; // the local sandbox has no desktop stream
    }
    if s.runtime == RUNTIME_HOST && b != Backend::Process {
        b = Backend::HostWebRTC; // the window itself is captured: an emulator's desktop is its window
    }
    if b == Backend::Process {
        return Err(Error::msg("an administrator has turned this emulator off"));
    }
    Ok(b)
}
