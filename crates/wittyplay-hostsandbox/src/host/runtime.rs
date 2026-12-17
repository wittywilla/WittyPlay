// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The runtime that runs emulators on this machine.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use wittyplay_docker::{Error, HOST_NETWORK, Info, LABEL_EMU, LABEL_SESSION, NetworkInfo, NetworkSpec, Runtime, Spec, Status};

use super::game::{Game, LogFile, start_game};
use super::plan::{Plan, plan_for};
use super::platform;

/// The Screen Recording permission, by the name the log and the server use.
pub const PERM_SCREEN_RECORDING: &str = "screen-recording";
/// The Accessibility permission, by the name the log and the server use.
pub const PERM_ACCESSIBILITY: &str = "accessibility";

/// One of the system's permissions, and whether the server has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permission {
    /// The permission's name.
    pub name: String,
    /// Whether the server has it.
    pub granted: bool,
}

/// What someone does about a missing permission, in plain words.
pub(crate) fn permission_fix(name: &str) -> String {
    let pane = if name == PERM_ACCESSIBILITY { "Accessibility" } else { "Screen Recording" };
    format!("Open System Settings \u{2192} Privacy & Security \u{2192} {pane}, turn on WittyMediaServer, then restart the server.")
}

/// Warns about each permission missing. The availability check says so when what it finds changes, and so once
/// each time the module starts; a refused game says so each time.
pub(crate) fn log_permissions(perms: &[Permission]) {
    for p in perms {
        if !p.granted {
            tracing::warn!(permission = p.name, fix = permission_fix(&p.name), "macOS permission missing");
        }
    }
}

/// Finds a program on this machine.
pub type LookFn = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// Runs emulators on this machine.
pub struct Host {
    /// A folder of the module's own, for logs.
    pub dir: PathBuf,
    /// Says where the encoder is (the one the server gave the module); found on `PATH` if it says nothing.
    pub ffmpeg: Option<Arc<dyn Fn() -> String + Send + Sync>>,
    /// Finds a program; the `PATH` search if `None`. For tests.
    pub look: Option<LookFn>,

    seq: AtomicU64,
    procs: Mutex<BTreeMap<String, Arc<Proc>>>,
    /// What the availability check last found, so it's logged once a change.
    perms_seen: Mutex<String>,
}

/// One emulator and everything started beside it.
struct Proc {
    spec: Spec,
    plan: Plan,
    inner: Mutex<ProcInner>,
}

struct ProcInner {
    info: Info,
    exited: Option<watch::Receiver<bool>>,
    log_path: Option<PathBuf>,
    cancel: Option<CancellationToken>,
    game: Option<Arc<Game>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> =
        if cfg!(windows) { vec![".exe".into(), ".cmd".into(), ".bat".into(), String::new()] } else { vec![String::new()] };
    for dir in std::env::split_paths(&path) {
        for e in &exts {
            let p = dir.join(format!("{name}{e}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

impl Host {
    /// A runtime that keeps its logs in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Host {
            dir: dir.into(),
            ffmpeg: None,
            look: None,
            seq: AtomicU64::new(0),
            procs: Mutex::new(BTreeMap::new()),
            perms_seen: Mutex::new(String::new()),
        }
    }

    fn look(&self, name: &str) -> Option<PathBuf> {
        match &self.look {
            Some(f) => f(name),
            None => which(name),
        }
    }

    fn ffmpeg(&self) -> Option<PathBuf> {
        if let Some(f) = &self.ffmpeg {
            let p = f();
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        self.look("ffmpeg")
    }

    /// The system's permissions the server has, where the system asks for any (a Mac). Elsewhere it's empty.
    pub fn permissions(&self) -> Vec<Permission> {
        platform::permissions()
    }

    /// Says, in words a person can act on, what this machine lacks to run emulators here.
    pub fn missing(&self) -> Vec<String> {
        let why = platform::unsupported();
        if !why.is_empty() {
            return vec![why];
        }
        let mut out = Vec::new();
        if self.ffmpeg().is_none() {
            out.push("FFmpeg isn't installed where the module can find it".to_string());
        }
        out.extend(platform::platform_missing());
        out
    }

    fn get(&self, id: &str) -> Result<Arc<Proc>, Error> {
        lock(&self.procs).get(id).cloned().ok_or_else(|| Error::msg("no such emulator"))
    }

    /// Passes one message from the player to the emulator: keys, the pointer, or a request for another
    /// bitrate. It's how the session's input reaches an emulator here.
    pub fn input(&self, id: &str, msg: &[u8]) -> Result<(), Error> {
        let p = self.get(id)?;
        let g = lock(&p.inner).game.clone().ok_or_else(|| Error::msg("it isn't running"))?;
        g.input(msg)
    }

    /// Lets go of every key held, when the player goes.
    pub fn release_input(&self, id: &str) {
        if let Ok(p) = self.get(id) {
            let g = lock(&p.inner).game.clone();
            if let Some(g) = g {
                g.release();
            }
        }
    }

    async fn set_paused(&self, id: &str, paused: bool) -> Result<(), Error> {
        let p = self.get(id)?;
        let g = lock(&p.inner).game.clone().ok_or_else(|| Error::msg("it isn't running"))?;
        g.suspend(paused)?;
        let mut st = lock(&p.inner);
        st.info.paused = paused;
        st.info.state = if paused { "paused" } else { "running" }.into();
        Ok(())
    }
}

/// The last `lines` lines of a file, from its last 64 KiB.
pub(crate) fn tail_file(path: &std::path::Path, lines: usize) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    const MOST: u64 = 64 << 10;
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    if size > MOST {
        f.seek(SeekFrom::Start(size - MOST))?;
    }
    let mut b = Vec::new();
    f.take(MOST).read_to_end(&mut b)?;
    let text = String::from_utf8_lossy(&b).into_owned();
    let all: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let from = if lines > 0 && all.len() > lines { all.len() - lines } else { 0 };
    Ok(all[from..].join("\n"))
}

#[async_trait::async_trait]
impl Runtime for Host {
    async fn available(&self) -> Status {
        let mut st = Status {
            host: format!("this machine ({})", platform::sandbox_name()),
            os: std::env::consts::OS.into(),
            arch: match std::env::consts::ARCH {
                "x86_64" => "amd64".into(),
                "aarch64" => "arm64".into(),
                "x86" => "386".into(),
                o => o.into(),
            },
            rootless: true,
            cpus: std::thread::available_parallelism().map(|n| n.get() as i64).unwrap_or(1),
            memory_mb: platform::memory_mb(),
            ..Status::default()
        };
        let m = self.missing();
        let perms = self.permissions();
        if !perms.is_empty() {
            let key = format!("{perms:?}");
            let changed = {
                let mut seen = lock(&self.perms_seen);
                let c = *seen != key;
                *seen = key;
                c
            };
            if changed {
                log_permissions(&perms);
            }
        }
        if !m.is_empty() {
            st.error = m.join("; ");
            return st;
        }
        st.available = true;
        st
    }

    /// Has nothing to do: there are no images here.
    async fn pull(&self, _reference: &str) -> Result<(), Error> {
        Ok(())
    }

    async fn create(&self, s: &Spec) -> Result<String, Error> {
        let plan = plan_for(s).map_err(|e| e.context("refusing to start an emulator here"))?;
        let m = self.missing();
        if !m.is_empty() {
            return Err(Error::UnavailableBecause(m.join("; ")));
        }
        let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("host-{}-{n}", std::process::id());
        let info = Info {
            id: id.clone(),
            name: s.name.clone(),
            state: "created".into(),
            labels: s.labels.clone(),
            created: now_secs(),
            ..Info::default()
        };
        lock(&self.procs).insert(
            id.clone(),
            Arc::new(Proc {
                spec: s.clone(),
                plan,
                inner: Mutex::new(ProcInner { info, exited: None, log_path: None, cancel: None, game: None }),
            }),
        );
        Ok(id)
    }

    /// Starts the emulator, then once its window is up, the capture and the encoder. It returns once the
    /// emulator has started; the rest follows in the background, and if it fails the emulator is stopped and its
    /// log says why.
    async fn start(&self, id: &str) -> Result<(), Error> {
        let p = self.get(id)?;
        tokio::fs::create_dir_all(&self.dir).await?;
        let ff = self.ffmpeg().ok_or_else(|| Error::msg("FFmpeg isn't installed where the module can find it"))?;
        let log_path = self.dir.join(format!("{}.log", p.spec.name));
        let logf = open_log(&log_path)?;
        let log = LogFile::new(logf);
        let cancel = CancellationToken::new();
        let tag =
            (p.spec.labels.get(LABEL_SESSION).cloned().unwrap_or_default(), p.spec.labels.get(LABEL_EMU).cloned().unwrap_or_default());
        let g = match start_game(cancel.clone(), p.plan.clone(), ff.to_string_lossy().into_owned(), log.clone(), tag.clone()) {
            Ok(g) => g,
            Err(e) => {
                cancel.cancel();
                tracing::warn!(session = tag.0, emulator = tag.1, path = p.plan.program, err = %e, "the emulator wouldn't start on this machine");
                return Err(e);
            }
        };
        tracing::info!(session = tag.0, emulator = tag.1, path = p.plan.program, pid = g.pid, log = %log_path.display(), "emulator started on this machine");
        let started = Instant::now();
        let (tx, rx) = watch::channel(false);
        {
            let mut st = lock(&p.inner);
            st.game = Some(g.clone());
            st.exited = Some(rx);
            st.cancel = Some(cancel.clone());
            st.log_path = Some(log_path.clone());
            st.info.running = true;
            st.info.state = "running".into();
        }
        let p2 = p.clone();
        tokio::spawn(async move {
            g.wait().await;
            cancel.cancel();
            let ran = format!("{:?}", Duration::from_secs(started.elapsed().as_secs()));
            let code = g.exit_code().unwrap_or(-1);
            if g.asked() {
                tracing::info!(session = tag.0, emulator = tag.1, ran, code, "the emulator exited");
            } else {
                // Nobody asked it to go. What it said last is logged with the session's end, from the logs; the
                // per-game file keeps all of it.
                tracing::warn!(session = tag.0, emulator = tag.1, ran, code, log = %log_path.display(), "the emulator ended by itself");
            }
            {
                let mut st = lock(&p2.inner);
                st.info.running = false;
                st.info.paused = false;
                st.info.state = "exited".into();
            }
            let _ = tx.send(true);
        });
        Ok(())
    }

    async fn stop(&self, id: &str, timeout: Duration) -> Result<(), Error> {
        let p = self.get(id)?;
        let (g, exited) = {
            let st = lock(&p.inner);
            (st.game.clone(), st.exited.clone())
        };
        let (Some(g), Some(mut exited)) = (g, exited) else { return Ok(()) };
        g.logger_note("stopping the emulator");
        g.stop(false);
        if tokio::time::timeout(timeout, exited.wait_for(|v| *v)).await.is_ok() {
            return Ok(());
        }
        g.warn_note("the emulator didn't stop in time; ending it");
        g.stop(true);
        if tokio::time::timeout(Duration::from_secs(5), exited.wait_for(|v| *v)).await.is_err() {
            tracing::error!("the emulator didn't end, even when killed");
            return Err(Error::msg("the emulator didn't end"));
        }
        Ok(())
    }

    async fn remove(&self, id: &str) -> Result<(), Error> {
        let p = self.get(id)?;
        let (has_game, gone) = {
            let st = lock(&p.inner);
            (st.game.is_some(), st.exited.as_ref().is_some_and(|e| *e.borrow()))
        };
        if has_game && !gone {
            self.stop(id, Duration::from_secs(2)).await?;
        }
        lock(&self.procs).remove(id);
        Ok(())
    }

    /// The emulator stops where it is, and the encoder keeps sending its last picture.
    async fn pause(&self, id: &str) -> Result<(), Error> {
        self.set_paused(id, true).await
    }

    async fn unpause(&self, id: &str) -> Result<(), Error> {
        self.set_paused(id, false).await
    }

    /// The end of the emulator's and the encoder's output.
    async fn logs(&self, id: &str, tail: usize) -> Result<String, Error> {
        let p = self.get(id)?;
        let Some(path) = lock(&p.inner).log_path.clone() else { return Ok(String::new()) };
        Ok(tail_file(&path, tail)?)
    }

    async fn inspect(&self, id: &str) -> Result<Info, Error> {
        Ok(lock(&self.get(id)?.inner).info.clone())
    }

    /// Only this module's own emulators are known: one left by a module that stopped went with it (a job
    /// object, a process group).
    async fn list(&self, labels: &BTreeMap<String, String>) -> Result<Vec<Info>, Error> {
        Ok(lock(&self.procs)
            .values()
            .map(|p| lock(&p.inner).info.clone())
            .filter(|i| labels.iter().all(|(k, v)| i.labels.get(k) == Some(v)))
            .collect())
    }

    /// Has nothing to make: the system's sandbox is the emulator's network.
    async fn ensure_network(&self, _n: &NetworkSpec) -> Result<NetworkInfo, Error> {
        Ok(NetworkInfo { id: HOST_NETWORK.into(), name: HOST_NETWORK.into(), ..NetworkInfo::default() })
    }
}

fn open_log(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}
