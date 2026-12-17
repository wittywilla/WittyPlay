// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's optional Docker backend: a standalone emulator (`wittyplay-emulators`) in a container of its
//! own, one per session. The process sandbox stays the default and is what every libretro core runs in. This
//! backend is off until an administrator turns it on, and when Docker can't be reached it says so and nothing
//! else changes.
//!
//! Only [`engine`] talks to the Docker daemon (a small HTTP client over its socket or named pipe). Everything
//! else here, and everything that uses this crate, speaks the small [`Runtime`] trait with this crate's own
//! types, so tests run against a fake ([`Fake`]) and nothing but the module's command links the engine.
//!
//! The same [`Spec`] also runs in the sandbox without Docker (`wittyplay-local`) and on this machine's own
//! desktop (`wittyplay-hostsandbox`), which are [`Runtime`]s too.

mod backend;
pub mod engine;
mod error;
mod fake;
mod kasmproxy;
mod lifecycle;
pub mod rfc3339;
mod spec;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use backend::{
    BACKENDS, Backend, Choice, Field, RUNTIME_DOCKER, RUNTIME_HOST, RUNTIME_LOCAL, Settings, choose, default_runtime, go_os,
    runtime_choices, schema,
};
pub use error::Error;
pub use fake::{Fake, FakeContainer};
pub use kasmproxy::{Body, KasmProxy, SANDBOX_POLICY, basic_auth_header, loopback_url, new_secret};
pub use lifecycle::{Container, DEFAULT_IDLE, DEFAULT_LIFETIME, DEFAULT_MAX_CONTAINERS, Lifecycle, NowFn, redact_keys};
pub use spec::{
    CONTAINER_APP_RUN, CONTAINER_BIOS, CONTAINER_EMU_HOME, CONTAINER_IO, CONTAINER_PROGRAM, CONTAINER_ROM, CONTAINER_SAVES, DEFAULT_APP_MB,
    DEFAULT_CPUS, DEFAULT_MEMORY_MB, DEFAULT_PIDS, DEFAULT_SHM_MB, DEFAULT_STOP, DEFAULT_TMP_MB, DEFAULT_UID, GPU, HOST_NETWORK,
    LOCAL_NETWORK, LOCAL_RTP_AUDIO, LOCAL_RTP_VIDEO, Limits, Request, build, check, clean_slash as clean_path, local_image, pinned,
};

/// Labels every WittyPlay container carries, so that what a crash left behind can be found and removed at the
/// next start, and nothing else on the machine is ever touched.
pub const LABEL_MANAGED: &str = "wittyplay.managed";
/// The session a container belongs to.
pub const LABEL_SESSION: &str = "wittyplay.session";
/// The person a container belongs to.
pub const LABEL_USER: &str = "wittyplay.user";
/// The emulator's id.
pub const LABEL_EMU: &str = "wittyplay.emulator";

/// KasmVNC's web server inside a container: plain HTTP inside the network; only the proxy reaches it.
pub const KASM_PORT: u16 = 6901;
/// The input agent inside a container: pad states from WittyPlay, over TCP.
pub const INPUT_PORT: u16 = 7000;

/// Whether Docker can be used.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Whether the daemon answered.
    pub available: bool,
    /// `DOCKER_HOST`, or the default socket.
    pub host: String,
    /// The daemon's API version.
    #[serde(rename = "apiVersion", default, skip_serializing_if = "String::is_empty")]
    pub api_version: String,
    /// The daemon's operating system.
    #[serde(rename = "os", default, skip_serializing_if = "String::is_empty")]
    pub os: String,
    /// The machine containers run on, in Go's names (`amd64`, `arm64`). On Docker Desktop that's the virtual
    /// machine, which is where an emulator's download has to fit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub arch: String,
    /// The daemon itself doesn't run as root, so reaching it isn't root on this machine.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rootless: bool,
    /// What the daemon has to give, for refusing what can't run here.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub cpus: i64,
    /// Memory in MB.
    #[serde(rename = "memoryMB", default, skip_serializing_if = "is_zero_i64")]
    pub memory_mb: i64,
    /// Why it isn't available.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// One folder or file from the host.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mount {
    /// On the host.
    pub source: String,
    /// In the container.
    pub target: String,
    /// Whether it can't be written.
    #[serde(rename = "readOnly")]
    pub read_only: bool,
}

/// Exposes a container port on the host. `host_ip` is always loopback: [`build`] refuses anything else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Publish {
    /// The container's port.
    pub port: u16,
    /// `tcp` or `udp`.
    pub proto: String,
    /// The address it's published on.
    #[serde(rename = "hostIp")]
    pub host_ip: IpAddr,
}

/// Everything a container is created with. [`build`] makes one; the engine turns it into the daemon's request
/// word for word.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spec {
    /// The container's name.
    pub name: String,
    /// The pinned image reference.
    pub image: String,
    /// `uid:gid`, never root.
    pub user: String,
    /// `KEY=value` lines.
    pub env: Vec<String>,
    /// The command.
    pub cmd: Vec<String>,
    /// WittyPlay's labels.
    pub labels: BTreeMap<String, String>,

    /// The root filesystem can't be written.
    pub read_only_root: bool,
    /// Capabilities dropped: always `ALL`.
    pub cap_drop: Vec<String>,
    /// Capabilities added: always none.
    pub cap_add: Vec<String>,
    /// Security options.
    pub security_opt: Vec<String>,
    /// Never set.
    pub privileged: bool,
    /// Run an init, so nothing outlives the emulator.
    pub init: bool,

    /// Processes allowed.
    pub pids_limit: i64,
    /// Memory in bytes.
    pub memory_bytes: i64,
    /// Processor time in billionths of a CPU.
    pub nano_cpus: i64,
    /// `/dev/shm`'s size.
    pub shm_bytes: i64,
    /// Temporary file systems by target, with their options.
    pub tmpfs: BTreeMap<String, String>,

    /// Folders and files from the host.
    pub mounts: Vec<Mount>,
    /// Host device paths mapped at the same path, such as `/dev/dri`.
    pub devices: Vec<String>,
    /// Ask the NVIDIA runtime for every GPU.
    pub nvidia_gpus: bool,

    /// For the sandbox without Docker (`wittyplay-local`), which has no images and no network at all. Docker's
    /// engine refuses such a spec.
    pub local: bool,
    /// An emulator on this machine's own desktop (`wittyplay-hostsandbox`). Docker's engine and the local
    /// sandbox refuse such a spec.
    pub host: bool,

    /// A network name; `isolated` for local.
    pub network: String,
    /// Published ports.
    pub publish: Vec<Publish>,
    /// Extra `host:ip` lines.
    pub extra_hosts: Vec<String>,

    /// How long a stop waits before it kills.
    pub stop_timeout: Duration,
}

/// What's known about a container.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its image.
    pub image: String,
    /// Whether it's running.
    pub running: bool,
    /// Whether it's frozen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// The daemon's word for its state.
    pub state: String,
    /// Its labels.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Its address on WittyPlay's network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip: Option<IpAddr>,
    /// Published ports by `6901/tcp`, on 127.0.0.1.
    #[serde(rename = "hostPorts", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub host_ports: BTreeMap<String, u16>,
    /// When it was made, in seconds since the Unix epoch (what the daemon says, as an RFC 3339 time, is
    /// read by [`rfc3339`]).
    #[serde(with = "rfc3339::serde_secs")]
    pub created: i64,
}

/// WittyPlay's own network.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetworkSpec {
    /// Its name.
    pub name: String,
    /// No way out of it, and no published ports. The proxy reaches containers at their address on it, which
    /// works where the host shares Docker's network (Linux).
    pub internal: bool,
}

/// The network as it was found or made.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkInfo {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Whether it's internal.
    pub internal: bool,
    /// The host's address on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<IpAddr>,
}

/// What WittyPlay asks of Docker. Every call may take as long as it takes: a caller that needs a limit wraps
/// the call in `tokio::time::timeout`, and dropping the future abandons the call.
#[async_trait::async_trait]
pub trait Runtime: Send + Sync {
    /// Whether the runtime can be used, and what it found.
    async fn available(&self) -> Status;
    /// Fetches an image.
    async fn pull(&self, reference: &str) -> Result<(), Error>;
    /// Makes a container from a spec; returns its id.
    async fn create(&self, spec: &Spec) -> Result<String, Error>;
    /// Starts it.
    async fn start(&self, id: &str) -> Result<(), Error>;
    /// Stops it, killing it after `timeout`.
    async fn stop(&self, id: &str, timeout: Duration) -> Result<(), Error>;
    /// Removes it.
    async fn remove(&self, id: &str) -> Result<(), Error>;
    /// Freezes every process in a container.
    async fn pause(&self, id: &str) -> Result<(), Error>;
    /// Lets them go on.
    async fn unpause(&self, id: &str) -> Result<(), Error>;
    /// The end of what a container said.
    async fn logs(&self, id: &str, tail: usize) -> Result<String, Error>;
    /// How a container is.
    async fn inspect(&self, id: &str) -> Result<Info, Error>;
    /// Finds containers carrying all of these labels, running or not.
    async fn list(&self, labels: &BTreeMap<String, String>) -> Result<Vec<Info>, Error>;
    /// Finds WittyPlay's network or makes it.
    async fn ensure_network(&self, n: &NetworkSpec) -> Result<NetworkInfo, Error>;
}
