// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The local sandbox as a [`Runtime`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::process::Command;
use tokio::sync::{Notify, watch};
use wittyplay_docker::{CONTAINER_EMU_HOME, Error, Info, LOCAL_NETWORK, NetworkInfo, NetworkSpec, Runtime, Spec, Status, check};

use crate::limits::{args_limits_only, prepare_limits_only};
use crate::proc::{Sig, own_group, signal_group};

/// The entrypoint that starts a display, sound, the input agent, the encoder and the emulator. The container
/// images copy the same file in (`docker/images/base/entrypoint.sh`), so both run the same script.
pub const ENTRYPOINT: &[u8] = include_bytes!("../../../docker/images/base/entrypoint.sh");

/// Where the entrypoint and the agent are inside the sandbox.
pub const TOOL_DIR: &str = "/run/wittyplay";

/// Programs the sandbox needs on this machine, besides bubblewrap and systemd-run.
const NEEDS: [&str; 6] = ["Xvfb", "xdpyinfo", "xdotool", "pulseaudio", "pactl", "ffmpeg"];

/// Finds a program on this machine.
pub type LookFn = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// The local sandbox.
pub struct Local {
    /// A folder of the module's own, for the entrypoint and logs.
    pub dir: PathBuf,
    /// The `wittyplay-input-agent` program. Empty: beside this program.
    pub agent: Option<PathBuf>,
    /// Finds a program; the `PATH` search if `None`. For tests.
    pub look: Option<LookFn>,
    /// Go's name for the system (`linux`, `freebsd`, `darwin`, ...); this system's if `None`. For tests.
    pub goos: Option<String>,

    seq: AtomicU64,
    procs: Mutex<BTreeMap<String, Arc<Proc>>>,
}

struct Running {
    pid: u32,
    exited: watch::Receiver<bool>,
    kill: Notify,
}

struct Proc {
    spec: Spec,
    inner: Mutex<ProcInner>,
}

struct ProcInner {
    info: Info,
    running: Option<Arc<Running>>,
    log_path: Option<PathBuf>,
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Finds a program on `PATH`.
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join(name);
        if let Ok(md) = std::fs::metadata(&p) {
            #[cfg(unix)]
            let exec = {
                use std::os::unix::fs::PermissionsExt;
                md.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let exec = true;
            if md.is_file() && exec {
                return Some(p);
            }
        }
    }
    None
}

impl Local {
    /// A local sandbox that keeps its entrypoint and logs in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Local { dir: dir.into(), agent: None, look: None, goos: None, seq: AtomicU64::new(0), procs: Mutex::new(BTreeMap::new()) }
    }

    fn look(&self, name: &str) -> Option<PathBuf> {
        match &self.look {
            Some(f) => f(name),
            None => which(name),
        }
    }

    fn goos(&self) -> String {
        self.goos.clone().unwrap_or_else(|| wittyplay_docker::go_os().to_string())
    }

    fn agent(&self) -> PathBuf {
        if let Some(a) = &self.agent
            && !a.as_os_str().is_empty()
        {
            return a.clone();
        }
        match std::env::current_exe() {
            Ok(me) => me.parent().map(|d| d.join("wittyplay-input-agent")).unwrap_or_else(|| "wittyplay-input-agent".into()),
            Err(_) => "wittyplay-input-agent".into(),
        }
    }

    /// What this machine lacks for the local sandbox, in words for a settings page.
    pub fn missing(&self) -> Vec<String> {
        let goos = self.goos();
        let agent_missing = !std::fs::metadata(self.agent()).is_ok_and(|m| !m.is_dir());
        if goos == "freebsd" {
            // No bubblewrap, and no sandbox an unprivileged program can use: resource limits only, which the
            // settings page says before it's chosen.
            let mut out = Vec::new();
            for n in std::iter::once("limits").chain(NEEDS) {
                if self.look(n).is_none() {
                    out.push(format!("{n} isn't installed"));
                }
            }
            if agent_missing {
                out.push("wittyplay-input-agent isn't beside the module".into());
            }
            return out;
        }
        if goos != "linux" {
            return vec![format!(
                "the local sandbox is bubblewrap, which only Linux has; on {goos} standalone emulators run on this machine's desktop or in Docker"
            )];
        }
        let mut out = Vec::new();
        if self.look("bwrap").is_none() {
            out.push("bubblewrap (the bwrap program) isn't installed".to_string());
        }
        if self.look("systemd-run").is_none() {
            out.push("systemd-run isn't here, and without it nothing holds an emulator to its memory and processor limits".to_string());
        }
        for n in NEEDS {
            if self.look(n).is_none() {
                out.push(format!("{n} isn't installed"));
            }
        }
        if agent_missing {
            out.push("wittyplay-input-agent isn't beside the module".into());
        }
        out
    }

    fn get(&self, id: &str) -> Result<Arc<Proc>, Error> {
        lock(&self.procs).get(id).cloned().ok_or_else(|| Error::msg("no such sandbox"))
    }
}

/// Reads the machine's memory from `/proc/meminfo`; 0 when it can't.
fn memory_mb() -> i64 {
    let Ok(s) = std::fs::read_to_string("/proc/meminfo") else { return 0 };
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:")
            && let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<i64>().ok())
        {
            return kb >> 10;
        }
    }
    0
}

/// The whole command for one sandbox: systemd-run holding the limits, then bubblewrap making the box, then the
/// entrypoint and the emulator. It's a function of the spec and three paths alone, so a test can hold every flag
/// in place.
pub fn args(s: &Spec, entrypoint: &str, agent: &str, unit: &str) -> Result<Vec<String>, Error> {
    check(s)?;
    if !s.local {
        return Err(Error::msg("this spec is for Docker, not the local sandbox"));
    }
    let mut a: Vec<String> =
        ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--unit", unit, "-p"].iter().map(|s| s.to_string()).collect();
    a.push(format!("MemoryMax={}", s.memory_bytes));
    a.extend(["-p".into(), "MemorySwapMax=0".into(), "-p".into(), format!("TasksMax={}", s.pids_limit), "-p".into()]);
    a.push(format!("CPUQuota={}%", s.nano_cpus / 10_000_000));
    for x in [
        "--",
        "bwrap",
        "--unshare-all",
        "--die-with-parent",
        "--cap-drop",
        "ALL",
        "--hostname",
        "wittyplay",
        "--clearenv",
        "--ro-bind",
        "/usr",
        "/usr",
    ] {
        a.push(x.into());
    }
    for d in [
        "/bin",
        "/sbin",
        "/lib",
        "/lib32",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/ld.so.conf.d",
        "/etc/alternatives",
        "/etc/fonts",
        "/etc/X11",
        "/etc/pulse",
        "/etc/glvnd",
        "/etc/vulkan",
        "/etc/OpenCL",
    ] {
        a.extend(["--ro-bind-try".into(), d.into(), d.into()]);
    }
    for x in ["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/run", "--dir", TOOL_DIR] {
        a.push(x.into());
    }
    for t in s.tmpfs.keys() {
        // A BTreeMap is already in the order of a sort.
        a.extend(["--tmpfs".into(), t.clone()]);
    }
    for m in &s.mounts {
        a.extend([(if m.read_only { "--ro-bind" } else { "--bind" }).to_string(), m.source.clone(), m.target.clone()]);
    }
    for d in &s.devices {
        a.extend(["--dev-bind".into(), d.clone(), d.clone()]);
    }
    a.extend([
        "--ro-bind".into(),
        entrypoint.into(),
        format!("{TOOL_DIR}/wittyplay-entrypoint"),
        "--ro-bind".into(),
        agent.into(),
        format!("{TOOL_DIR}/wittyplay-input-agent"),
    ]);
    a.extend(["--setenv".into(), "PATH".into(), format!("{TOOL_DIR}:/usr/local/bin:/usr/bin:/bin")]);
    for kv in &s.env {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        a.extend(["--setenv".into(), k.into(), v.into()]);
    }
    a.extend(["--chdir".into(), CONTAINER_EMU_HOME.into(), "--".into(), format!("{TOOL_DIR}/wittyplay-entrypoint")]);
    a.extend(s.cmd.iter().cloned());
    Ok(a)
}

fn to_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[async_trait::async_trait]
impl Runtime for Local {
    async fn available(&self) -> Status {
        let goos = self.goos();
        let host = if goos == "freebsd" {
            "this machine, with a display of its own and resource limits only"
        } else {
            "this machine's own sandbox (bubblewrap)"
        };
        let mut st = Status {
            host: host.into(),
            os: std::env::consts::OS.into(),
            arch: go_arch(),
            rootless: true,
            cpus: std::thread::available_parallelism().map(|n| n.get() as i64).unwrap_or(1),
            memory_mb: memory_mb(),
            ..Status::default()
        };
        let m = self.missing();
        if !m.is_empty() {
            st.error = m.join("; ");
            return st;
        }
        st.available = true;
        st
    }

    /// Has nothing to do: there are no images.
    async fn pull(&self, _reference: &str) -> Result<(), Error> {
        Ok(())
    }

    /// Notes a sandbox to start. Nothing runs yet.
    async fn create(&self, s: &Spec) -> Result<String, Error> {
        check(s).map_err(|e| e.context("refusing to make a sandbox"))?;
        if !s.local {
            return Err(Error::msg("this spec is for Docker, not the local sandbox"));
        }
        let m = self.missing();
        if !m.is_empty() {
            return Err(Error::UnavailableBecause(m.join("; ")));
        }
        let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("local-{}-{n}", std::process::id());
        let info = Info {
            id: id.clone(),
            name: s.name.clone(),
            state: "created".into(),
            labels: s.labels.clone(),
            created: now_secs(),
            ..Info::default()
        };
        lock(&self.procs)
            .insert(id.clone(), Arc::new(Proc { spec: s.clone(), inner: Mutex::new(ProcInner { info, running: None, log_path: None }) }));
        Ok(id)
    }

    /// Runs the sandbox.
    async fn start(&self, id: &str) -> Result<(), Error> {
        let p = self.get(id)?;
        tokio::fs::create_dir_all(&self.dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700));
        }
        let entry = self.dir.join("entrypoint.sh");
        match write_entrypoint(&entry) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(e) => return Err(e.into()),
        }
        let args = if self.goos() == "freebsd" {
            let work = self.dir.join(id.replace("local-", "run-"));
            prepare_limits_only(&work, &entry, &self.agent())?;
            let display = 100 + (self.seq.load(Ordering::SeqCst) % 800) as i64;
            args_limits_only(&p.spec, &to_str(&entry), &to_str(&self.agent()), &to_str(&work), display)?
        } else {
            args(&p.spec, &to_str(&entry), &to_str(&self.agent()), &format!("wittyplay-{}", id.replace("local-", "")))?
        };
        let path = self.look(&args[0]).ok_or_else(|| Error::msg(format!("{} isn't installed", args[0])))?;
        let log_path = self.dir.join(format!("{}.log", p.spec.name));
        let log = open_log(&log_path)?;
        let log2 = log.try_clone()?;
        let mut cmd = Command::new(path);
        cmd.args(&args[1..]).stdout(Stdio::from(log)).stderr(Stdio::from(log2)).stdin(Stdio::null()).env_clear();
        cmd.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        cmd.env("XDG_RUNTIME_DIR", std::env::var("XDG_RUNTIME_DIR").unwrap_or_default());
        cmd.env("DBUS_SESSION_BUS_ADDRESS", std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default());
        own_group(&mut cmd);
        let mut child = cmd.spawn()?;
        let pid = child.id().ok_or_else(|| Error::msg("the sandbox ended at once"))?;
        let (tx, rx) = watch::channel(false);
        let run = Arc::new(Running { pid, exited: rx, kill: Notify::new() });
        {
            let mut g = lock(&p.inner);
            g.running = Some(run.clone());
            g.log_path = Some(log_path);
            g.info.running = true;
            g.info.state = "running".into();
        }
        let p2 = p.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = child.wait() => {}
                _ = run.kill.notified() => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                }
            }
            {
                let mut g = lock(&p2.inner);
                g.info.running = false;
                g.info.paused = false;
                g.info.state = "exited".into();
            }
            let _ = tx.send(true);
        });
        Ok(())
    }

    /// Asks the sandbox to end, and ends it if it hasn't within `timeout`.
    async fn stop(&self, id: &str, timeout: Duration) -> Result<(), Error> {
        let p = self.get(id)?;
        let Some(run) = lock(&p.inner).running.clone() else { return Ok(()) };
        signal_group(run.pid, Sig::Cont);
        signal_group(run.pid, Sig::Term);
        let mut ex = run.exited.clone();
        if tokio::time::timeout(timeout, ex.wait_for(|v| *v)).await.is_ok() {
            return Ok(());
        }
        signal_group(run.pid, Sig::Kill);
        run.kill.notify_one();
        if tokio::time::timeout(Duration::from_secs(5), ex.wait_for(|v| *v)).await.is_err() {
            return Err(Error::msg("the sandbox didn't end"));
        }
        Ok(())
    }

    /// Forgets a sandbox, ending it first if it's still there.
    async fn remove(&self, id: &str) -> Result<(), Error> {
        let p = self.get(id)?;
        let (run, log) = {
            let g = lock(&p.inner);
            (g.running.clone(), g.log_path.clone())
        };
        if let Some(run) = run
            && !*run.exited.borrow()
        {
            let _ = self.stop(id, Duration::from_secs(2)).await;
        }
        if let Some(l) = log {
            let _ = std::fs::remove_file(l);
        }
        lock(&self.procs).remove(id);
        Ok(())
    }

    /// Freezes every process in the sandbox.
    async fn pause(&self, id: &str) -> Result<(), Error> {
        self.freeze(id, true)
    }

    /// Lets them go on.
    async fn unpause(&self, id: &str) -> Result<(), Error> {
        self.freeze(id, false)
    }

    /// The end of what the sandbox said, at most 64 KiB.
    async fn logs(&self, id: &str, _tail: usize) -> Result<String, Error> {
        let p = self.get(id)?;
        let Some(path) = lock(&p.inner).log_path.clone() else { return Ok(String::new()) };
        let b = std::fs::read(path)?;
        let b = if b.len() > 64 << 10 { &b[b.len() - (64 << 10)..] } else { &b[..] };
        Ok(String::from_utf8_lossy(b).into_owned())
    }

    /// How a sandbox is.
    async fn inspect(&self, id: &str) -> Result<Info, Error> {
        Ok(lock(&self.get(id)?.inner).info.clone())
    }

    /// Finds this process's sandboxes. One left by a process that has gone doesn't exist: it died with it.
    async fn list(&self, labels: &BTreeMap<String, String>) -> Result<Vec<Info>, Error> {
        Ok(lock(&self.procs)
            .values()
            .map(|p| lock(&p.inner).info.clone())
            .filter(|i| labels.iter().all(|(k, v)| i.labels.get(k) == Some(v)))
            .collect())
    }

    /// Has nothing to make: a sandbox has no network.
    async fn ensure_network(&self, _n: &NetworkSpec) -> Result<NetworkInfo, Error> {
        Ok(NetworkInfo { name: LOCAL_NETWORK.into(), internal: true, ..NetworkInfo::default() })
    }
}

impl Local {
    fn freeze(&self, id: &str, paused: bool) -> Result<(), Error> {
        let p = self.get(id)?;
        let Some(run) = lock(&p.inner).running.clone() else { return Err(Error::msg("not running")) };
        signal_group(run.pid, if paused { Sig::Stop } else { Sig::Cont });
        let mut g = lock(&p.inner);
        g.info.paused = paused;
        g.info.state = if paused { "paused" } else { "running" }.into();
        Ok(())
    }
}

fn go_arch() -> String {
    match std::env::consts::ARCH {
        "x86_64" => "amd64".into(),
        "aarch64" => "arm64".into(),
        "x86" => "386".into(),
        other => other.into(),
    }
}

fn write_entrypoint(path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o500);
    }
    o.open(path)?.write_all(ENTRYPOINT)
}

fn open_log(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}
