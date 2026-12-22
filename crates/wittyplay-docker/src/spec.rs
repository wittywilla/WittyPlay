// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The hardened container spec: everything a container gets is decided in [`build`], in one place, and
//! [`check`] holds a spec made any other way to the same rules.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use crate::{Error, INPUT_PORT, KASM_PORT, LABEL_EMU, LABEL_MANAGED, LABEL_SESSION, LABEL_USER, Mount, Publish, Spec};

/// The unprivileged user a container runs as.
pub const DEFAULT_UID: i64 = 1000;
/// Processes a container may have.
pub const DEFAULT_PIDS: i64 = 512;
/// Memory a container may have, in MB.
pub const DEFAULT_MEMORY_MB: i64 = 4096;
/// Processors a container may have.
pub const DEFAULT_CPUS: f64 = 2.0;
/// `/dev/shm`'s size in MB: Chromium-style GPU stacks and PulseAudio want a real one.
pub const DEFAULT_SHM_MB: i64 = 512;
/// `/tmp`'s size in MB.
pub const DEFAULT_TMP_MB: i64 = 256;
/// The size of the AppImage tmpfs in MB: an unpacked AppImage (the largest listed is a few hundred MB packed).
pub const DEFAULT_APP_MB: i64 = 1536;
/// How long a stop waits before it kills.
pub const DEFAULT_STOP: Duration = Duration::from_secs(20);
/// The game file, read-only.
pub const CONTAINER_ROM: &str = "/game";
/// This person's saves and settings for this emulator.
pub const CONTAINER_SAVES: &str = "/saves";
/// Firmware the person provided, read-only.
pub const CONTAINER_BIOS: &str = "/bios";
/// `HOME`, which is a tmpfs: config is linked into the saves.
pub const CONTAINER_EMU_HOME: &str = "/home/emu";
/// An emulator installed by the emulators crate, read-only, for an image that runs the program it's given
/// rather than one of its own.
pub const CONTAINER_PROGRAM: &str = "/opt/emulator";
/// Where an AppImage unpacks itself (`--appimage-extract-and-run`): the one place with exec, as FUSE isn't
/// available to an unprivileged container.
pub const CONTAINER_APP_RUN: &str = "/run/app";
/// Where a local sandbox finds the socket to WittyPlay.
pub const CONTAINER_IO: &str = "/run/wittyplay/io";
/// The network a local spec names: none at all but its own loopback.
pub const LOCAL_NETWORK: &str = "isolated";
/// The network a host spec names: the system's own sandbox decides what the emulator may reach (on a Mac and in
/// a FreeBSD jail, nothing), and only the encoder beside it sends anything, to WittyPlay on loopback.
pub const HOST_NETWORK: &str = "this-machine";
/// The port a local sandbox's FFmpeg sends video RTP to on its own loopback, where the agent picks it up.
pub const LOCAL_RTP_VIDEO: i64 = 5004;
/// The port a local sandbox's FFmpeg sends audio RTP to.
pub const LOCAL_RTP_AUDIO: i64 = 5006;

/// What a session asks for. Paths are on the host and must be absolute; [`build`] checks every one.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// The session's id: 8 to 64 hex digits.
    pub session_id: String,
    /// The person's id.
    pub user_id: i64,
    /// The emulator's id, for the label.
    pub emulator: String,
    /// The pinned reference: `repo@sha256:...`.
    pub image: String,
    /// The game file.
    pub rom: String,
    /// This person's folder for this emulator.
    pub save_dir: String,
    /// Optional.
    pub bios_dir: String,
    /// An installed emulator's folder, for an image without one built in. Optional.
    pub program_dir: String,
    /// The program in `program_dir` is an AppImage. Only then does the container get [`CONTAINER_APP_RUN`], the
    /// one tmpfs where files may be executed (still nosuid and nodev), for the AppImage to unpack itself into:
    /// FUSE isn't available to an unprivileged container. It needs `program_dir`.
    pub app_image: bool,
    /// The command.
    pub cmd: Vec<String>,
    /// More `KEY=value` lines.
    pub env: Vec<String>,

    /// `pipe` or `kasmvnc`.
    pub stream: String,
    /// WittyPlay's bridge network. Empty means none: no network at all, which leaves only the pipe stream's RTP
    /// impossible, so [`build`] refuses that combination.
    pub network: String,
    /// Publishes the stream port on 127.0.0.1, for a host that can't reach a container's address on the network
    /// (Docker Desktop). Never on another address.
    pub publish_loopback: bool,
    /// Where the in-container FFmpeg sends RTP: the host's address on the network. A desktop sends only its sound.
    pub rtp_host: String,
    /// The video RTP port.
    pub rtp_video: i64,
    /// The audio RTP port.
    pub rtp_audio: i64,
    /// The per-session secret the container's KasmVNC requires.
    pub kasm_token: String,
    /// The per-session secret the input agent requires.
    pub input_token: String,

    /// Asks for the sandbox without Docker: no image, and no network at all. The picture, sound and input cross
    /// through a socket in `io_dir` instead.
    pub local: bool,
    /// That socket's folder on the host, for local only.
    pub io_dir: String,
    /// Asks for the emulator to run on this machine's own desktop, in the system's own sandbox, captured there
    /// and sent as RTP to `rtp_host`, which must be loopback. No image, no ports.
    pub host: bool,

    /// The stream's width; zero (with a zero height) means 1280x720.
    pub width: i64,
    /// The stream's height.
    pub height: i64,
    /// The frame rate; zero means 60.
    pub fps: i64,
    /// The starting bitrate in kbit/s; zero means 6000.
    pub kbps: i64,
    /// `x264` (the processor) or `vaapi` (the graphics card, which needs `gpu.dri`).
    pub encoder: String,
    /// The input agent's key map as JSON, or empty for its own.
    pub keys: String,

    /// Limits on the container.
    pub limits: Limits,
    /// Graphics passthrough.
    pub gpu: GPU,
}

/// Limits on one container. Zero means the default.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limits {
    /// The user id.
    pub uid: i64,
    /// Processes.
    pub pids: i64,
    /// Memory in MB.
    pub memory_mb: i64,
    /// Processors.
    pub cpus: f64,
    /// `/dev/shm` in MB.
    pub shm_mb: i64,
    /// `/tmp` in MB.
    pub tmp_mb: i64,
    /// The size of [`CONTAINER_APP_RUN`] in MB, for an AppImage.
    pub app_mb: i64,
}

/// Optional passthrough, off unless an administrator turns it on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[allow(clippy::upper_case_acronyms)]
pub struct GPU {
    /// `/dev/dri`: Intel and AMD, and the Mesa stack in the image.
    #[serde(rename = "DRI", default)]
    pub dri: bool,
    /// The NVIDIA container runtime's device request.
    #[serde(rename = "Nvidia", default)]
    pub nvidia: bool,
}

static VALID_SESSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-f0-9]{8,64}$").unwrap());
static VALID_EMU_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,63}$").unwrap());
// An image built on this machine has no registry digest. Its own id is as fixed: it names the image's contents,
// and no tag can be moved onto it.
static LOCAL_IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^sha256:[0-9a-f]{64}$").unwrap());
static PINNED_IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[a-z0-9]+([._-][a-z0-9]+)*(:[0-9]+)?(/[a-z0-9]+([._-][a-z0-9]+)*)+(:[A-Za-z0-9_][A-Za-z0-9._-]{0,127})?@sha256:[0-9a-f]{64}$",
    )
    .unwrap()
});
static ENV_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z_][A-Z0-9_]{0,63}$").unwrap());

/// Variables a caller may not set: they would change what the loader does or where the program looks for its
/// libraries.
const ENV_DENIED: [&str; 6] = ["LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT", "PATH", "HOME", "USER"];

pub(crate) fn valid_emu_id(id: &str) -> bool {
    VALID_EMU_ID.is_match(id)
}

/// Says an image reference names a digest.
pub fn pinned(reference: &str) -> bool {
    PINNED_IMAGE.is_match(reference) || LOCAL_IMAGE.is_match(reference)
}

/// Says a reference is an image id on this machine, which can't be pulled.
pub fn local_image(reference: &str) -> bool {
    LOCAL_IMAGE.is_match(reference)
}

fn split_kv(kv: &str) -> (&str, &str) {
    kv.split_once('=').unwrap_or((kv, ""))
}

fn base_name(p: &str) -> &str {
    #[cfg(windows)]
    let sep = |c: char| c == '/' || c == '\\';
    #[cfg(not(windows))]
    let sep = |c: char| c == '/';
    let t = p.trim_end_matches(sep);
    if t.is_empty() {
        return if p.is_empty() { "." } else { "/" };
    }
    t.rsplit(sep).next().unwrap_or(t)
}

#[cfg(not(windows))]
fn is_abs(p: &str) -> bool {
    p.starts_with('/')
}

#[cfg(windows)]
fn is_abs(p: &str) -> bool {
    std::path::Path::new(p).is_absolute()
}

/// Go's `path.Clean`: lexical, with slashes.
pub fn clean_slash(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let rooted = p.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

/// Go's `filepath.Clean` on this system.
#[cfg(not(windows))]
pub(crate) fn clean(p: &str) -> String {
    clean_slash(p)
}

/// Go's `filepath.Clean`, lexically, for Windows paths.
#[cfg(windows)]
pub(crate) fn clean(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let s = p.replace('/', "\\");
    let (prefix, rest) = match s.as_bytes() {
        [d, b':', ..] if d.is_ascii_alphabetic() => (s[..2].to_string(), &s[2..]),
        _ if s.starts_with("\\\\") => ("\\\\".to_string(), &s[2..]),
        _ => (String::new(), &s[..]),
    };
    let rooted = rest.starts_with('\\');
    let mut out: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("\\");
    let body = if rooted {
        format!("\\{joined}")
    } else if joined.is_empty() && prefix.is_empty() {
        ".".into()
    } else {
        joined
    };
    format!("{prefix}{body}")
}

fn err(s: impl Into<String>) -> Error {
    Error::Message(s.into())
}

/// Makes the hardened [`Spec`] for one session. Everything a container gets is decided here, in one place, and
/// a test checks every field.
pub fn build(mut r: Request) -> Result<Spec, Error> {
    if !VALID_SESSION.is_match(&r.session_id) {
        return Err(err("bad session id"));
    }
    if !VALID_EMU_ID.is_match(&r.emulator) {
        return Err(err("bad emulator id"));
    }
    if r.local && r.host {
        return Err(err("a game runs in the local sandbox or on this machine, not both"));
    }
    if r.host {
        if !r.image.is_empty() || r.stream != "pipe" || r.publish_loopback || r.gpu.dri || r.gpu.nvidia {
            return Err(err("an emulator on this machine has no images, no desktop stream, no ports and no devices passed through"));
        }
        if r.rtp_host != "127.0.0.1" {
            return Err(err("an emulator on this machine sends its picture to loopback only"));
        }
        r.network = HOST_NETWORK.into();
    } else if r.local {
        if !r.image.is_empty() || r.stream != "pipe" || r.publish_loopback {
            return Err(err("the local sandbox has no images, no desktop stream and no ports"));
        }
        host_path(&r.io_dir).map_err(|e| err(format!("the socket's folder: {e}")))?;
        r.network = LOCAL_NETWORK.into();
        r.rtp_host = "127.0.0.1".into();
        r.rtp_video = LOCAL_RTP_VIDEO;
        r.rtp_audio = LOCAL_RTP_AUDIO;
    } else if !pinned(&r.image) {
        return Err(Error::NotPinned);
    }
    let host_encoders = ["videotoolbox", "nvenc", "qsv", "amf"];
    if !r.encoder.is_empty() && r.encoder != "x264" && r.encoder != "vaapi" && !(r.host && host_encoders.contains(&r.encoder.as_str())) {
        return Err(err(format!("encoder {:?} isn't one for this kind of sandbox", r.encoder)));
    }
    if r.encoder == "vaapi" && !r.gpu.dri {
        return Err(err("encoding on the graphics card needs it passed through (docker.gpu DRI)"));
    }
    if r.width == 0 && r.height == 0 {
        r.width = 1280;
        r.height = 720;
    }
    if r.fps == 0 {
        r.fps = 60;
    }
    if r.kbps == 0 {
        r.kbps = 6000;
    }
    if r.width < 320
        || r.width > 3840
        || r.height < 240
        || r.height > 2160
        || r.width % 2 != 0
        || r.height % 2 != 0
        || r.fps < 15
        || r.fps > 120
        || r.kbps < 300
        || r.kbps > 50000
    {
        return Err(err("the stream's size, rate or bitrate is out of range"));
    }
    if r.keys.len() > 8192 || r.keys.contains(['\n', '\r', '\0']) {
        return Err(err("the key map is too long"));
    }
    for (name, p) in [("game", &r.rom), ("save folder", &r.save_dir)] {
        host_path(p).map_err(|e| err(format!("the {name}: {e}")))?;
    }
    if !r.bios_dir.is_empty() {
        host_path(&r.bios_dir).map_err(|e| err(format!("the BIOS folder: {e}")))?;
    }
    if r.stream != "pipe" && r.stream != "kasmvnc" {
        return Err(err(format!("stream {:?} is neither pipe nor kasmvnc", r.stream)));
    }
    if r.network.is_empty() || r.network == "none" {
        return Err(err("a stream needs WittyPlay's own network; none was given"));
    }
    if r.network == "host" || r.network == "bridge" || r.network.starts_with("container:") {
        return Err(err(format!("network {:?} is shared with more than this session", r.network)));
    }
    let l = r.limits.with_defaults();
    if l.uid <= 0 {
        return Err(err("a container never runs as root"));
    }

    let mut env: Vec<String> = vec![
        format!("HOME={CONTAINER_EMU_HOME}"),
        format!("XDG_CONFIG_HOME={CONTAINER_SAVES}/config"),
        format!("XDG_DATA_HOME={CONTAINER_SAVES}/data"),
        "XDG_RUNTIME_DIR=/tmp/runtime".into(),
        "DISPLAY=:1".into(),
        "PULSE_SERVER=unix:/tmp/runtime/pulse/native".into(),
        format!("WITTYPLAY_STREAM={}", r.stream),
        format!("WITTYPLAY_ROM={CONTAINER_ROM}/{}", base_name(&r.rom)),
        format!("WITTYPLAY_INPUT_PORT={INPUT_PORT}"),
        format!("WITTYPLAY_WIDTH={}", r.width),
        format!("WITTYPLAY_HEIGHT={}", r.height),
        format!("WITTYPLAY_FPS={}", r.fps),
        format!("WITTYPLAY_KBPS={}", r.kbps),
    ];
    if !r.encoder.is_empty() {
        env.push(format!("WITTYPLAY_ENCODER={}", r.encoder));
    }
    if !r.keys.is_empty() {
        env.push(format!("WITTYPLAY_KEYS={}", r.keys));
    }
    if r.local {
        env.push(format!("WITTYPLAY_IO={CONTAINER_IO}"));
    }
    if !r.bios_dir.is_empty() {
        env.push(format!("WITTYPLAY_BIOS={CONTAINER_BIOS}"));
    }
    if r.input_token.len() < 32 {
        return Err(err("the input agent needs a per-session secret"));
    }
    env.push(format!("WITTYPLAY_INPUT_TOKEN={}", r.input_token));
    match r.stream.as_str() {
        "pipe" => {
            if r.rtp_host.is_empty() || r.rtp_video <= 0 || r.rtp_audio <= 0 {
                return Err(err("the pipe stream needs somewhere to send its RTP"));
            }
            env.push(format!("WITTYPLAY_RTP_HOST={}", r.rtp_host));
            env.push(format!("WITTYPLAY_RTP_VIDEO={}", r.rtp_video));
            env.push(format!("WITTYPLAY_RTP_AUDIO={}", r.rtp_audio));
        }
        _ => {
            if r.kasm_token.len() < 32 {
                return Err(err("KasmVNC needs a per-session secret"));
            }
            if r.rtp_host.is_empty() || r.rtp_audio <= 0 {
                return Err(err("a desktop needs somewhere to send its sound"));
            }
            env.push(format!("WITTYPLAY_RTP_HOST={}", r.rtp_host));
            env.push(format!("WITTYPLAY_RTP_AUDIO={}", r.rtp_audio));
            env.push(format!("WITTYPLAY_KASM_PORT={KASM_PORT}"));
            env.push(format!("WITTYPLAY_KASM_TOKEN={}", r.kasm_token));
        }
    }
    for kv in &r.env {
        let (k, has) = match kv.split_once('=') {
            Some((k, _)) => (k, true),
            None => (kv.as_str(), false),
        };
        if !has || !ENV_KEY.is_match(k) || ENV_DENIED.contains(&k) || k.starts_with("WITTYPLAY_") {
            return Err(err(format!("the variable {k:?} can't be set")));
        }
        env.push(kv.clone());
    }

    let mut mounts = vec![
        Mount { source: r.rom.clone(), target: format!("{CONTAINER_ROM}/{}", base_name(&r.rom)), read_only: true },
        Mount { source: r.save_dir.clone(), target: CONTAINER_SAVES.into(), read_only: false },
    ];
    if !r.bios_dir.is_empty() {
        mounts.push(Mount { source: r.bios_dir.clone(), target: CONTAINER_BIOS.into(), read_only: true });
    }
    if !r.program_dir.is_empty() {
        host_path(&r.program_dir).map_err(|e| err(format!("the emulator's folder: {e}")))?;
        mounts.push(Mount { source: r.program_dir.clone(), target: CONTAINER_PROGRAM.into(), read_only: true });
    }
    if r.local {
        mounts.push(Mount { source: r.io_dir.clone(), target: CONTAINER_IO.into(), read_only: false });
    }
    if r.app_image && r.program_dir.is_empty() {
        return Err(err("an AppImage needs the emulator's folder"));
    }

    let mut tmpfs = BTreeMap::new();
    tmpfs.insert("/tmp".to_string(), format!("rw,noexec,nosuid,nodev,size={}m,mode=1777", l.tmp_mb));
    tmpfs.insert(CONTAINER_EMU_HOME.to_string(), format!("rw,noexec,nosuid,nodev,size=64m,uid={},gid={},mode=0700", l.uid, l.uid));
    let mut labels = BTreeMap::new();
    labels.insert(LABEL_MANAGED.to_string(), "true".to_string());
    labels.insert(LABEL_SESSION.to_string(), r.session_id.clone());
    labels.insert(LABEL_USER.to_string(), r.user_id.to_string());
    labels.insert(LABEL_EMU.to_string(), r.emulator.clone());

    let mut s = Spec {
        name: format!("wittyplay-{}", &r.session_id[..r.session_id.len().min(16)]),
        image: r.image.clone(),
        user: format!("{}:{}", l.uid, l.uid),
        env,
        cmd: r.cmd.clone(),
        labels,
        read_only_root: true,
        cap_drop: vec!["ALL".into()],
        // Docker applies its default seccomp profile unless told otherwise; it's named here so the rule is
        // written down, and no "seccomp=unconfined" can sneak in beside it.
        security_opt: vec!["no-new-privileges:true".into()],
        privileged: false,
        init: true,
        pids_limit: l.pids,
        memory_bytes: l.memory_mb << 20,
        nano_cpus: (l.cpus * 1e9) as i64,
        shm_bytes: l.shm_mb << 20,
        tmpfs,
        mounts,
        local: r.local,
        host: r.host,
        network: r.network.clone(),
        stop_timeout: DEFAULT_STOP,
        ..Spec::default()
    };
    if r.app_image {
        // The only exec-allowed tmpfs, and only for an AppImage. TMPDIR points the AppImage runtime's
        // --appimage-extract-and-run here.
        s.tmpfs.insert(
            CONTAINER_APP_RUN.to_string(),
            format!("rw,exec,nosuid,nodev,size={}m,uid={},gid={},mode=0700", l.app_mb, l.uid, l.uid),
        );
        s.env.push("APPIMAGE_EXTRACT_AND_RUN=1".into());
        s.env.push(format!("TMPDIR={CONTAINER_APP_RUN}"));
    }
    if r.publish_loopback {
        let port = if r.stream == "pipe" { INPUT_PORT } else { KASM_PORT };
        // On another machine's daemon (Docker Desktop's virtual machine) the relay isn't on the container's
        // network either, so it's reached through the host's gateway name.
        let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        s.publish = vec![Publish { port, proto: "tcp".into(), host_ip: lo }];
        if r.stream == "kasmvnc" {
            s.publish.push(Publish { port: INPUT_PORT, proto: "tcp".into(), host_ip: lo });
        }
    }
    if r.gpu.dri {
        s.devices = vec!["/dev/dri".into()];
    }
    s.nvidia_gpus = r.gpu.nvidia;
    Ok(s)
}

impl Limits {
    /// Fills in the defaults for what's zero.
    pub fn with_defaults(&self) -> Limits {
        let mut l = self.clone();
        if l.uid == 0 {
            l.uid = DEFAULT_UID;
        }
        if l.pids <= 0 {
            l.pids = DEFAULT_PIDS;
        }
        if l.memory_mb <= 0 {
            l.memory_mb = DEFAULT_MEMORY_MB;
        }
        if l.cpus <= 0.0 {
            l.cpus = DEFAULT_CPUS;
        }
        if l.shm_mb <= 0 {
            l.shm_mb = DEFAULT_SHM_MB;
        }
        if l.tmp_mb <= 0 {
            l.tmp_mb = DEFAULT_TMP_MB;
        }
        if l.app_mb <= 0 {
            l.app_mb = DEFAULT_APP_MB;
        }
        l
    }
}

/// Checks a path that will be mounted: absolute, clean, and not one of the places that would hand a container
/// the machine.
pub(crate) fn host_path(p: &str) -> Result<(), Error> {
    if p.is_empty() || !is_abs(p) {
        return Err(err("isn't an absolute path"));
    }
    if clean(p) != p {
        return Err(err("isn't a clean path"));
    }
    // These and everything under them. /run and /var/run are refused themselves, and so is what the system keeps
    // there, but not /run/media and /run/user/<id>/..., where Linux mounts people's own disks.
    for bad in [
        "/etc",
        "/proc",
        "/sys",
        "/dev",
        "/boot",
        "/root",
        "/var/run",
        "/var/lib/docker",
        "/var/lib/containers",
        "/run/docker",
        "/run/containerd",
        "/run/podman",
        "/run/systemd",
        "/run/dbus",
        "/run/secrets",
    ] {
        if p == bad || p.strip_prefix(bad).is_some_and(|r| r.starts_with('/')) {
            return Err(err(format!("{p} can't be given to a container")));
        }
    }
    if ["/", "/run", "/var", "/usr", "/home"].contains(&p) {
        return Err(err(format!("{p} can't be given to a container")));
    }
    // A daemon's socket is the machine: Docker's, Podman's, containerd's, whatever its folder.
    let low = p.to_lowercase();
    if low.ends_with(".sock") || low.contains("docker.sock") || low.contains("podman.sock") || low.contains("containerd.sock") {
        return Err(err("a daemon's socket is never given to a container"));
    }
    Ok(())
}

/// Says what's wrong with a [`Spec`], if anything: the same rules [`build`] follows, for a spec made some other
/// way. The engine runs it before every create, so nothing weaker reaches Docker.
pub fn check(s: &Spec) -> Result<(), Error> {
    let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
    if s.user.is_empty() || s.user == "0" || s.user.starts_with("0:") || s.user.starts_with("root") {
        return Err(err("a container never runs as root"));
    }
    if !s.read_only_root {
        return Err(err("the root filesystem must be read-only"));
    }
    if s.cap_drop != ["ALL"] || !s.cap_add.is_empty() {
        return Err(err("every capability must be dropped, and none added"));
    }
    if !s.security_opt.iter().any(|o| o == "no-new-privileges:true") {
        return Err(err("no-new-privileges must be set"));
    }
    if s.privileged {
        return Err(err("a container is never privileged"));
    }
    if s.pids_limit <= 0 || s.memory_bytes <= 0 || s.nano_cpus <= 0 {
        return Err(err("a container needs pids, memory and CPU limits"));
    }
    let n = s.network.as_str();
    if n.is_empty() || n == "host" || n == "bridge" || n == "none" || n.starts_with("container:") {
        return Err(err(format!("network {n:?} isn't WittyPlay's own")));
    }
    if s.local != (n == LOCAL_NETWORK) {
        return Err(err("only the local sandbox, and always the local sandbox, has no network"));
    }
    if s.local && (!s.image.is_empty() || !s.publish.is_empty() || !s.extra_hosts.is_empty() || s.nvidia_gpus) {
        return Err(err("the local sandbox has no images, ports or hosts"));
    }
    if s.host != (n == HOST_NETWORK) || (s.host && s.local) {
        return Err(err("only an emulator on this machine, and always one, names this machine's network"));
    }
    if s.host && (!s.image.is_empty() || !s.publish.is_empty() || !s.extra_hosts.is_empty() || s.nvidia_gpus || !s.devices.is_empty()) {
        return Err(err("an emulator on this machine has no images, ports, hosts or devices"));
    }
    if s.labels.get(LABEL_MANAGED).map(String::as_str) != Some("true") || s.labels.get(LABEL_SESSION).is_none_or(String::is_empty) {
        return Err(err("a container must carry WittyPlay's labels"));
    }
    if !s.local && !s.host && !pinned(&s.image) {
        return Err(Error::NotPinned);
    }
    if !s.init {
        return Err(err("a container needs an init, so that nothing outlives its emulator"));
    }
    for e in &s.env {
        let (k, _) = split_kv(e);
        if k == "LD_PRELOAD" || k == "LD_LIBRARY_PATH" || k == "LD_AUDIT" || k == "DOCKER_HOST" {
            return Err(err(format!("the variable {k} can't be set")));
        }
    }
    for o in &s.security_opt {
        if o.contains("unconfined") || o.starts_with("seccomp") || o.starts_with("apparmor") {
            return Err(err(format!("security option {o:?} weakens the default profile")));
        }
    }
    if !s.tmpfs.contains_key("/tmp") {
        return Err(err("/tmp must be a tmpfs"));
    }
    for (target, opts) in &s.tmpfs {
        let o: Vec<&str> = opts.split(',').collect();
        if !o.contains(&"nosuid") || !o.contains(&"nodev") {
            return Err(err(format!("tmpfs {target} must be nosuid and nodev")));
        }
        if target != CONTAINER_APP_RUN && !o.contains(&"noexec") {
            return Err(err(format!("tmpfs {target} must be noexec; only {CONTAINER_APP_RUN} may run programs")));
        }
    }
    for p in &s.publish {
        if p.host_ip != lo {
            return Err(err("a port is only ever published on 127.0.0.1"));
        }
    }
    let mut roms = 0;
    let rom_prefix = format!("{CONTAINER_ROM}/");
    for m in &s.mounts {
        host_path(&m.source).map_err(|e| err(format!("mount {}: {e}", m.source)))?;
        if m.target.starts_with(&rom_prefix) {
            roms += 1;
        }
        if m.target != CONTAINER_SAVES
            && m.target != CONTAINER_BIOS
            && m.target != CONTAINER_PROGRAM
            && !m.target.starts_with(&rom_prefix)
            && !(s.local && m.target == CONTAINER_IO)
        {
            return Err(err(format!("{} isn't somewhere WittyPlay mounts anything", m.target)));
        }
        if (m.target == CONTAINER_ROM || m.target.starts_with(&rom_prefix) || m.target == CONTAINER_BIOS || m.target == CONTAINER_PROGRAM)
            && !m.read_only
        {
            return Err(err(format!("{} must be read-only", m.target)));
        }
    }
    if roms != 1 {
        return Err(err("a container gets exactly one game, read-only"));
    }
    for d in &s.devices {
        if d != "/dev/dri" {
            return Err(err(format!("device {d} isn't one WittyPlay passes through")));
        }
    }
    Ok(())
}
