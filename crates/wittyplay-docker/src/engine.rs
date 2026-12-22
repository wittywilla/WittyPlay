// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The [`Runtime`] backed by a real Docker daemon, through its HTTP API over the daemon's socket (a Unix socket,
//! a Windows named pipe, or plain TCP). This is the only module in WittyPlay that talks to the daemon.
//!
//! The client is a few hundred lines on hyper's HTTP/1 connection: one connection for each call, which is what
//! a game's few calls need and costs nothing while idle.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{Error, Info, LABEL_MANAGED, NetworkInfo, NetworkSpec, Runtime, Spec, Status, check, pinned};

mod host;

pub use host::{Endpoint, parse_host};

/// The newest API this client speaks. A daemon that is older is spoken to at its own version.
const MAX_API: (u32, u32) = (1, 52);
/// The oldest API the calls here need.
const MIN_API: (u32, u32) = (1, 41);
/// The most of a container's output kept.
const LOG_LIMIT: usize = 64 << 10;
/// The most of an ordinary answer read.
const BODY_LIMIT: usize = 8 << 20;
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
const PULL_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The Docker daemon.
pub struct Engine {
    endpoint: Endpoint,
    host: String,
    api: tokio::sync::Mutex<Option<String>>,
}

struct Answer {
    status: StatusCode,
    body: Bytes,
}

impl Engine {
    /// Makes an engine for `DOCKER_HOST`, or the platform's default socket. It doesn't reach the daemon:
    /// [`Runtime::available`] does, and says what it found.
    pub fn connect() -> Result<Engine, Error> {
        let env = std::env::var("DOCKER_HOST").unwrap_or_default();
        Engine::connect_to(&env)
    }

    /// Makes an engine for one daemon address (`unix:///path`, `tcp://host:port`, `npipe:////./pipe/name`), or
    /// the default if it's empty.
    pub fn connect_to(host: &str) -> Result<Engine, Error> {
        let endpoint = parse_host(host).map_err(|e| Error::UnavailableBecause(e.to_string()))?;
        let shown = if host.is_empty() { endpoint.describe() } else { host.to_string() };
        Ok(Engine { endpoint, host: shown, api: tokio::sync::Mutex::new(None) })
    }

    /// Lets go of the connection. There's none kept, so there's nothing to do.
    pub fn close(&self) {}

    async fn call_io<T>(
        &self,
        io: T,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(hyper::Response<hyper::body::Incoming>, tokio::task::JoinHandle<()>), Error>
    where
        T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut send, conn) = hyper::client::conn::http1::handshake::<_, Full<Bytes>>(TokioIo::new(io))
            .await
            .map_err(|e| Error::UnavailableBecause(e.to_string()))?;
        let task = tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut b = Request::builder().method(method).uri(path).header("Host", "docker").header("User-Agent", "wittyplay");
        let payload = match body {
            Some(v) => {
                b = b.header("Content-Type", "application/json");
                Bytes::from(v)
            }
            None => Bytes::new(),
        };
        let req = b.body(Full::new(payload)).map_err(|e| Error::msg(e.to_string()))?;
        let resp = send.send_request(req).await.map_err(|e| Error::UnavailableBecause(e.to_string()))?;
        Ok((resp, task))
    }

    async fn open(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(hyper::Response<hyper::body::Incoming>, tokio::task::JoinHandle<()>), Error> {
        let connect = async {
            match &self.endpoint {
                Endpoint::Tcp(addr) => {
                    let s = tokio::net::TcpStream::connect(addr).await?;
                    self.call_io(s, method, path, body).await
                }
                #[cfg(unix)]
                Endpoint::Unix(p) => {
                    let s = tokio::net::UnixStream::connect(p).await?;
                    self.call_io(s, method, path, body).await
                }
                #[cfg(windows)]
                Endpoint::Pipe(name) => {
                    let s = tokio::net::windows::named_pipe::ClientOptions::new().open(name)?;
                    self.call_io(s, method, path, body).await
                }
                #[cfg(not(unix))]
                Endpoint::Unix(_) => Err(Error::UnavailableBecause("Unix sockets aren't available on this system".into())),
                #[cfg(not(windows))]
                Endpoint::Pipe(_) => Err(Error::UnavailableBecause("named pipes are only on Windows".into())),
            }
        };
        match tokio::time::timeout(Duration::from_secs(10), connect).await {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(Error::Io(e))) => Err(Error::UnavailableBecause(e.to_string())),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(Error::UnavailableBecause("the daemon didn't answer in time".into())),
        }
    }

    async fn version(&self) -> Result<String, Error> {
        let mut g = self.api.lock().await;
        if let Some(v) = &*g {
            return Ok(v.clone());
        }
        let v = self.negotiate().await?;
        *g = Some(v.clone());
        Ok(v)
    }

    /// Pings the daemon and returns the API version to speak, `v1.NN`, and what it said of itself.
    async fn ping(&self) -> Result<(String, String), Error> {
        let a = self.plain(Method::GET, "/_ping", None, Duration::from_secs(5)).await?;
        let (_, headers) = a.1;
        let api = headers.get("api-version").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let os = headers.get("ostype").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        if !a.0.status.is_success() {
            return Err(Error::UnavailableBecause(format!("the daemon answered {}", a.0.status)));
        }
        Ok((api, os))
    }

    async fn negotiate(&self) -> Result<String, Error> {
        let (api, _) = self.ping().await?;
        Ok(negotiated(&api))
    }

    /// One call whose answer is read whole (to `BODY_LIMIT`), without the version prefix.
    async fn plain(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        limit: Duration,
    ) -> Result<(Answer, (StatusCode, hyper::HeaderMap)), Error> {
        let run = async {
            let (resp, task) = self.open(method, path, body).await?;
            let status = resp.status();
            let headers = resp.headers().clone();
            let bytes = read_limited(resp.into_body(), BODY_LIMIT).await?;
            task.abort();
            Ok::<_, Error>((Answer { status, body: bytes }, (status, headers)))
        };
        tokio::time::timeout(limit, run).await.map_err(|_| Error::UnavailableBecause("the daemon didn't answer in time".into()))?
    }

    /// A versioned call: the answer, or the daemon's own words for what went wrong.
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Answer, Error> {
        let v = self.version().await?;
        let payload = body.map(|b| serde_json::to_vec(&b).unwrap_or_default());
        let (a, _) = self.plain(method, &format!("/{v}{path}"), payload, CALL_TIMEOUT).await?;
        ok_or_message(a)
    }

    /// The daemon's own view of a container, as it sent it.
    pub async fn raw_inspect(&self, id: &str) -> Result<Value, Error> {
        let a = self.call(Method::GET, &format!("/containers/{}/json", enc(id)), None).await?;
        serde_json::from_slice(&a.body).map_err(|e| Error::msg(e.to_string()))
    }

    /// Removes a network (a test's own).
    pub async fn remove_network(&self, id: &str) -> Result<(), Error> {
        self.call(Method::DELETE, &format!("/networks/{}", enc(id)), None).await.map(|_| ())
    }
}

fn negotiated(api: &str) -> String {
    let parse = |s: &str| {
        let (a, b) = s.split_once('.')?;
        Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))
    };
    let server = parse(api).unwrap_or(MIN_API);
    let (a, b) = server.min(MAX_API);
    format!("v{a}.{b}")
}

fn ok_or_message(a: Answer) -> Result<Answer, Error> {
    if a.status.as_u16() < 400 {
        return Ok(a);
    }
    let msg = serde_json::from_slice::<Value>(&a.body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| String::from_utf8_lossy(&a.body).trim().to_string());
    let msg = if msg.is_empty() { a.status.to_string() } else { msg };
    Err(Error::Message(msg))
}

async fn read_limited(mut body: hyper::body::Incoming, limit: usize) -> Result<Bytes, Error> {
    let mut out = Vec::new();
    while let Some(f) = body.frame().await {
        let f = f.map_err(|e| Error::UnavailableBecause(e.to_string()))?;
        if let Some(d) = f.data_ref() {
            let room = limit.saturating_sub(out.len());
            out.extend_from_slice(&d[..d.len().min(room)]);
            if out.len() >= limit {
                break;
            }
        }
    }
    Ok(Bytes::from(out))
}

/// Percent-encodes what goes into a path or a query.
pub(crate) fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Turns the kernel's name for a processor into a container image's: `x86_64` is `amd64`.
pub fn go_arch(a: &str) -> String {
    match a {
        "x86_64" | "amd64" => "amd64".into(),
        "aarch64" | "arm64" => "arm64".into(),
        "armv7l" | "armv6l" | "arm" => "arm".into(),
        other => other.into(),
    }
}

/// Splits the frames Docker puts output in (a header of the stream and a length, then the bytes) and keeps at
/// most `limit` bytes of them.
pub fn demux_logs(data: &[u8], limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 8 <= data.len() && out.len() < limit {
        let n = u32::from_be_bytes([data[i + 4], data[i + 5], data[i + 6], data[i + 7]]) as usize;
        i += 8;
        let end = (i + n).min(data.len());
        let room = limit - out.len();
        out.extend_from_slice(&data[i..end.min(i + room)]);
        i = end;
    }
    out
}

fn as_str(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn labels_of(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
        .unwrap_or_default()
}

/// The daemon's inspect answer, as an [`Info`].
pub fn info_from_inspect(c: &Value) -> Info {
    let mut info = Info {
        id: as_str(c, "Id"),
        name: as_str(c, "Name").trim_start_matches('/').to_string(),
        image: as_str(c, "Image"),
        labels: labels_of(c.pointer("/Config/Labels")),
        ..Info::default()
    };
    if let Some(st) = c.get("State") {
        info.running = st.get("Running").and_then(Value::as_bool).unwrap_or(false);
        info.paused = st.get("Paused").and_then(Value::as_bool).unwrap_or(false);
        info.state = as_str(st, "Status");
    }
    if let Some(t) = crate::rfc3339::parse(&as_str(c, "Created")) {
        info.created = t;
    }
    if let Some(nets) = c.pointer("/NetworkSettings/Networks").and_then(Value::as_object) {
        let mut names: Vec<&String> = nets.keys().collect();
        names.sort();
        for n in names {
            if let Some(ip) = nets[n].get("IPAddress").and_then(Value::as_str).and_then(|s| s.parse::<IpAddr>().ok()) {
                info.ip = Some(ip);
                break;
            }
        }
    }
    if let Some(ports) = c.pointer("/NetworkSettings/Ports").and_then(Value::as_object) {
        for (port, binds) in ports {
            for b in binds.as_array().into_iter().flatten() {
                let ip = as_str(b, "HostIp").parse::<IpAddr>();
                if let (Ok(n), Ok(ip)) = (as_str(b, "HostPort").parse::<u16>(), ip)
                    && ip.is_loopback()
                {
                    info.host_ports.insert(port.clone(), n);
                }
            }
        }
    }
    info
}

/// The body the daemon is asked to create a container with, word for word from the spec.
pub fn create_body(s: &Spec) -> Value {
    let mut host = json!({
        "NetworkMode": s.network,
        "ReadonlyRootfs": s.read_only_root,
        "CapDrop": s.cap_drop,
        "CapAdd": s.cap_add,
        "SecurityOpt": s.security_opt,
        "Privileged": s.privileged,
        "Init": s.init,
        "ShmSize": s.shm_bytes,
        "Tmpfs": s.tmpfs,
        "ExtraHosts": s.extra_hosts,
        "Memory": s.memory_bytes,
        "MemorySwap": s.memory_bytes, // no swap beyond the limit
        "NanoCpus": s.nano_cpus,
        "PidsLimit": s.pids_limit,
    });
    let mounts: Vec<Value> = s
        .mounts
        .iter()
        .map(|m| json!({"Type": "bind", "Source": m.source, "Target": m.target, "ReadOnly": m.read_only, "BindOptions": {"Propagation": "rprivate"}}))
        .collect();
    host["Mounts"] = Value::Array(mounts);
    if !s.devices.is_empty() {
        host["Devices"] =
            Value::Array(s.devices.iter().map(|d| json!({"PathOnHost": d, "PathInContainer": d, "CgroupPermissions": "rw"})).collect());
    }
    if s.nvidia_gpus {
        host["DeviceRequests"] =
            json!([{"Driver": "nvidia", "Count": -1, "Capabilities": [["gpu", "video", "graphics", "compute", "utility"]]}]);
    }
    let mut cfg = json!({
        "Image": s.image,
        "User": s.user,
        "Env": s.env,
        "Cmd": if s.cmd.is_empty() { Value::Null } else { json!(s.cmd) },
        "Labels": s.labels,
        "StopTimeout": s.stop_timeout.as_secs(),
    });
    if !s.publish.is_empty() {
        let mut exposed = serde_json::Map::new();
        let mut bindings = serde_json::Map::new();
        for p in &s.publish {
            let key = format!("{}/{}", p.port, p.proto);
            exposed.insert(key.clone(), json!({}));
            // A free port, on loopback.
            bindings.insert(key, json!([{"HostIp": p.host_ip.to_string(), "HostPort": ""}]));
        }
        cfg["ExposedPorts"] = Value::Object(exposed);
        host["PortBindings"] = Value::Object(bindings);
    }
    cfg["HostConfig"] = host;
    cfg
}

/// The tag and name the daemon wants for pulling a pinned reference: `repo` and `sha256:...`, or the whole
/// reference when it has no digest.
fn pull_parts(reference: &str) -> (String, String) {
    match reference.split_once('@') {
        Some((name, digest)) => {
            let last = name.rsplit('/').next().unwrap_or(name);
            let name = match last.find(':') {
                Some(i) => &name[..name.len() - last.len() + i],
                None => name,
            };
            (name.to_string(), digest.to_string())
        }
        None => (reference.to_string(), "latest".to_string()),
    }
}

#[async_trait::async_trait]
impl Runtime for Engine {
    async fn available(&self) -> Status {
        let mut st = Status { host: self.host.clone(), ..Status::default() };
        let (api, os) = match self.ping().await {
            Ok(v) => v,
            Err(e) => {
                st.error = e.to_string();
                return st;
            }
        };
        *self.api.lock().await = Some(negotiated(&api));
        st.available = true;
        st.api_version = api;
        st.os = os;
        // What machine it is and whether the daemon is rootless. Not knowing isn't a failure.
        if let Ok(a) = self.call(Method::GET, "/info", None).await
            && let Ok(v) = serde_json::from_slice::<Value>(&a.body)
        {
            st.arch = go_arch(&as_str(&v, "Architecture"));
            st.cpus = v.get("NCPU").and_then(Value::as_i64).unwrap_or(0);
            st.memory_mb = v.get("MemTotal").and_then(Value::as_i64).unwrap_or(0) >> 20;
            st.rootless = v
                .get("SecurityOptions")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().filter_map(Value::as_str).any(|o| o.contains("rootless")));
        }
        st
    }

    async fn pull(&self, reference: &str) -> Result<(), Error> {
        if !pinned(reference) {
            return Err(Error::NotPinned);
        }
        let v = self.version().await?;
        let (name, tag) = pull_parts(reference);
        let path = format!("/{v}/images/create?fromImage={}&tag={}", enc(&name), enc(&tag));
        let run = async {
            let (resp, task) = self.open(Method::POST, &path, None).await?;
            let status = resp.status();
            let mut body = resp.into_body();
            if status.as_u16() >= 400 {
                let bytes = read_limited(body, BODY_LIMIT).await?;
                task.abort();
                return ok_or_message(Answer { status, body: bytes }).map(|_| ());
            }
            // A stream of JSON lines: progress, and an "error" line if it failed.
            let mut line: Vec<u8> = Vec::new();
            let mut failure: Option<String> = None;
            let mut scan = |line: &mut Vec<u8>| {
                if let Ok(v) = serde_json::from_slice::<Value>(line)
                    && let Some(e) = v.get("error").and_then(Value::as_str)
                {
                    failure = Some(e.to_string());
                }
                line.clear();
            };
            while let Some(f) = body.frame().await {
                let f = f.map_err(|e| Error::UnavailableBecause(e.to_string()))?;
                if let Some(d) = f.data_ref() {
                    for &b in d.iter() {
                        if b == b'\n' {
                            scan(&mut line);
                        } else if line.len() < (1 << 20) {
                            line.push(b);
                        }
                    }
                }
            }
            scan(&mut line);
            task.abort();
            match failure {
                Some(e) => Err(Error::Message(e)),
                None => Ok(()),
            }
        };
        tokio::time::timeout(PULL_TIMEOUT, run).await.map_err(|_| Error::msg("pulling the image took too long"))?
    }

    async fn create(&self, s: &Spec) -> Result<String, Error> {
        check(s).map_err(|e| e.context("refusing to create a container"))?;
        if s.local || !pinned(&s.image) {
            return Err(Error::NotPinned.context("refusing to create a container"));
        }
        let a = self.call(Method::POST, &format!("/containers/create?name={}", enc(&s.name)), Some(create_body(s))).await?;
        let v: Value = serde_json::from_slice(&a.body).map_err(|e| Error::msg(e.to_string()))?;
        Ok(as_str(&v, "Id"))
    }

    async fn start(&self, id: &str) -> Result<(), Error> {
        self.call(Method::POST, &format!("/containers/{}/start", enc(id)), None).await.map(|_| ())
    }

    async fn stop(&self, id: &str, timeout: Duration) -> Result<(), Error> {
        self.call(Method::POST, &format!("/containers/{}/stop?t={}", enc(id), timeout.as_secs()), None).await.map(|_| ())
    }

    async fn pause(&self, id: &str) -> Result<(), Error> {
        self.call(Method::POST, &format!("/containers/{}/pause", enc(id)), None).await.map(|_| ())
    }

    async fn unpause(&self, id: &str) -> Result<(), Error> {
        self.call(Method::POST, &format!("/containers/{}/unpause", enc(id)), None).await.map(|_| ())
    }

    async fn remove(&self, id: &str) -> Result<(), Error> {
        self.call(Method::DELETE, &format!("/containers/{}?force=true&v=true", enc(id)), None).await.map(|_| ())
    }

    async fn logs(&self, id: &str, tail: usize) -> Result<String, Error> {
        let a = self.call(Method::GET, &format!("/containers/{}/logs?stdout=1&stderr=1&tail={}", enc(id), tail.max(1)), None).await?;
        Ok(String::from_utf8_lossy(&demux_logs(&a.body, LOG_LIMIT)).into_owned())
    }

    async fn inspect(&self, id: &str) -> Result<Info, Error> {
        Ok(info_from_inspect(&self.raw_inspect(id).await?))
    }

    async fn list(&self, labels: &BTreeMap<String, String>) -> Result<Vec<Info>, Error> {
        let filters: Vec<String> = labels.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let f = json!({"label": filters}).to_string();
        let a = self.call(Method::GET, &format!("/containers/json?all=1&filters={}", enc(&f)), None).await?;
        let items: Vec<Value> = serde_json::from_slice(&a.body).map_err(|e| Error::msg(e.to_string()))?;
        Ok(items
            .iter()
            .map(|c| {
                let name = c
                    .get("Names")
                    .and_then(Value::as_array)
                    .and_then(|n| n.first())
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim_start_matches('/')
                    .to_string();
                let state = as_str(c, "State");
                Info {
                    id: as_str(c, "Id"),
                    name,
                    image: as_str(c, "Image"),
                    labels: labels_of(c.get("Labels")),
                    running: state == "running",
                    state,
                    created: c.get("Created").and_then(Value::as_i64).unwrap_or(0),
                    ..Info::default()
                }
            })
            .collect())
    }

    /// Finds WittyPlay's network or makes it: a bridge of its own, with no inter-container traffic, so one
    /// session can't reach another.
    async fn ensure_network(&self, n: &NetworkSpec) -> Result<NetworkInfo, Error> {
        let path = format!("/networks/{}", enc(&n.name));
        let got = match self.call(Method::GET, &path, None).await {
            Ok(a) => a,
            Err(_) => {
                self.call(
                    Method::POST,
                    "/networks/create",
                    Some(json!({
                        "Name": n.name,
                        "Driver": "bridge",
                        "Internal": n.internal,
                        "Options": {
                            "com.docker.network.bridge.enable_icc": "false",
                            "com.docker.network.bridge.host_binding_ipv4": "127.0.0.1",
                            "com.docker.network.bridge.enable_ip_masquerade": (!n.internal).to_string(),
                        },
                        "Labels": {LABEL_MANAGED: "true"},
                    })),
                )
                .await
                .map_err(|e| e.context("making WittyPlay's Docker network"))?;
                self.call(Method::GET, &path, None).await?
            }
        };
        let v: Value = serde_json::from_slice(&got.body).map_err(|e| Error::msg(e.to_string()))?;
        let mut info = NetworkInfo {
            id: as_str(&v, "Id"),
            name: as_str(&v, "Name"),
            internal: v.get("Internal").and_then(Value::as_bool).unwrap_or(false),
            gateway: None,
        };
        for c in v.pointer("/IPAM/Config").and_then(Value::as_array).into_iter().flatten() {
            if let Ok(g) = as_str(c, "Gateway").parse::<IpAddr>() {
                info.gateway = Some(g);
                break;
            }
        }
        Ok(info)
    }
}

#[cfg(test)]
mod tests;
