// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the tests that run a real game share: the runner program with its built-in test core, a
//! real FFmpeg when one is found, and an in-memory WebSocket pair.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::mpsc;
use wittyplay_ipc as ipc;

use crate::hello::{Hello, STREAM_VERSION};
use crate::session::{Manager, Session};
use crate::wsv2::{WebSocket, WsKind, WsMessage, WsRead, WsWrite};
use crate::{Config, Options};

/// The runner, built once for the whole run, or why it couldn't be.
pub(crate) fn runner() -> &'static Result<String, String> {
    static R: OnceLock<Result<String, String>> = OnceLock::new();
    R.get_or_init(|| {
        if let Ok(p) = std::env::var("WITTYPLAY_TEST_RUNNER") {
            return Ok(p);
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // target/<profile>/deps/<test> -> target
        let profile_dir = exe.parent().and_then(|p| p.parent()).ok_or("no target folder")?.to_path_buf();
        let target = profile_dir.parent().ok_or("no target folder")?.to_path_buf();
        let name = if cfg!(windows) { "wittyplay-game-runner.exe" } else { "wittyplay-game-runner" };
        let built = profile_dir.join(name);
        let st = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "-q", "-p", "wittyplay-runner"])
            .env("CARGO_TARGET_DIR", &target)
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() || !built.exists() {
            return Err("the runner could not be built".into());
        }
        Ok(built.to_string_lossy().into_owned())
    })
}

/// The folder the test programs were built into (`target/debug`).
fn profile_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    exe.parent().and_then(|p| p.parent()).map(PathBuf::from).ok_or_else(|| "no target folder".to_string())
}

/// Builds the fake core (and its not-a-core example) once, and says where its library is.
fn fakecore_lib() -> &'static Result<PathBuf, String> {
    static L: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    L.get_or_init(|| {
        let dir = profile_dir()?;
        let target = dir.parent().ok_or("no target folder")?.to_path_buf();
        let st = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "-q", "-p", "wittyplay-fakecore", "--lib", "--examples"])
            .env("CARGO_TARGET_DIR", &target)
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() {
            return Err("the fake core could not be built".into());
        }
        Ok(dir)
    })
}

fn lib_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{stem}.dylib")
    } else {
        format!("lib{stem}.so")
    }
}

/// A copy of the fake core that behaves as `variant` says, in a folder of its own; `None`, saying
/// why, where there isn't one to be had. The empty variant is the one that works. The behaviour
/// comes from the file name, which the core reads, so on Windows only the good one exists.
pub(crate) fn fake_core(variant: &str) -> Option<(tempfile::TempDir, PathBuf)> {
    let dir = match fakecore_lib() {
        Ok(d) => d,
        Err(e) => {
            skip(&format!("no fake core: {e}"));
            return None;
        }
    };
    if cfg!(windows) && !variant.is_empty() {
        skip("a variant of the fake core can't be made on Windows");
        return None;
    }
    let (from, name) = if variant == "notacore" {
        (dir.join("examples").join(lib_name("notacore")), "notacore".to_string())
    } else {
        (
            dir.join(lib_name("wittyplay_fakecore")),
            if variant.is_empty() { "fake_libretro".into() } else { format!("fake_libretro--{variant}") },
        )
    };
    let out = tempfile::tempdir().ok()?;
    let ext = from.extension()?.to_string_lossy().into_owned();
    let to = out.path().join(format!("{name}.{ext}"));
    std::fs::copy(&from, &to).ok()?;
    Some((out, to))
}

/// The fake runner (it fails as a test says), built once, or why it couldn't be.
pub(crate) fn fake_runner() -> &'static Result<String, String> {
    static R: OnceLock<Result<String, String>> = OnceLock::new();
    R.get_or_init(|| {
        let dir = profile_dir()?;
        let target = dir.parent().ok_or("no target folder")?.to_path_buf();
        let name = if cfg!(windows) { "wittyplay-fake-runner.exe" } else { "wittyplay-fake-runner" };
        let built = dir.join(name);
        let st = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "-q", "-p", "wittyplay-stream", "--bin", "wittyplay-fake-runner"])
            .env("CARGO_TARGET_DIR", &target)
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() || !built.exists() {
            return Err("the fake runner could not be built".into());
        }
        Ok(built.to_string_lossy().into_owned())
    })
}

/// A manager whose runner is the fake one, set to behave as `mode` says; `None` when it can't be built.
pub(crate) fn fake_manager(mode: &str) -> Option<Manager> {
    let runner = match fake_runner() {
        Ok(r) => r.clone(),
        Err(e) => {
            skip(&format!("no fake runner: {e}"));
            return None;
        }
    };
    let cfg = Config {
        runner,
        runner_args: vec![mode.into()],
        ffmpeg: "ffmpeg-is-not-needed".into(),
        have_encoder: Arc::new(|_| true),
        loopback_only: true,
        ..Config::default()
    };
    Some(Manager::new(cfg))
}

/// Options for a game on the fake runner, in folders that stay for the run.
pub(crate) fn fake_options(core: &str) -> Options {
    let dir = |_: ()| tempfile::tempdir().unwrap().keep().to_string_lossy().into_owned();
    Options {
        user_id: 1,
        item_id: 7,
        title: "Test".into(),
        core: core.into(),
        rom: "fake".into(),
        system_dir: dir(()),
        save_dir: dir(()),
        ..Options::default()
    }
}

/// FFmpeg, if there is one: `WMS_TEST_FFMPEG`, or the first on the path.
pub(crate) fn ffmpeg() -> Option<String> {
    if let Ok(p) = std::env::var("WMS_TEST_FFMPEG") {
        return Some(p);
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(name)).find(|p| p.is_file()))
        .map(|p| p.to_string_lossy().into_owned())
}

/// Says why a test is being skipped, and that it was.
pub(crate) fn skip(why: &str) {
    eprintln!("SKIPPED: {why}");
}

/// A manager with the real runner; `None` when there's no runner to be had.
pub(crate) fn manager(with_ffmpeg: bool) -> Option<Manager> {
    let runner = match runner() {
        Ok(r) => r.clone(),
        Err(e) => {
            skip(&format!("no runner: {e}"));
            return None;
        }
    };
    let mut cfg = Config { runner, runner_args: vec!["-normal-priority".into()], loopback_only: true, ..Config::default() };
    if with_ffmpeg {
        let Some(ff) = ffmpeg() else {
            skip("no FFmpeg on PATH; set WMS_TEST_FFMPEG to run this");
            return None;
        };
        let text = std::process::Command::new(&ff)
            .args(["-hide_banner", "-encoders"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        cfg.ffmpeg = ff;
        cfg.have_encoder = Arc::new(move |n| text.contains(&format!(" {n} ")));
    } else {
        cfg.ffmpeg = "no-ffmpeg-needed".into();
        cfg.have_encoder = Arc::new(|_| false);
    }
    Some(Manager::new(cfg))
}

/// Starts the built-in test core on a one-line game file.
pub(crate) async fn start_game(m: &Manager, save: PathBuf, resume: bool) -> (Arc<Session>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game.wittytest");
    std::fs::write(&rom, b"a test game").unwrap();
    let s = m
        .start(Options {
            user_id: 1,
            item_id: 7,
            title: "Test".into(),
            core: ipc::TEST_CORE.into(),
            rom: rom.to_string_lossy().into_owned(),
            system_dir: dir.path().to_string_lossy().into_owned(),
            save_dir: save.to_string_lossy().into_owned(),
            resume,
            ..Options::default()
        })
        .await
        .expect("the game starts");
    (s, dir)
}

/// One end of an in-memory WebSocket.
pub(crate) struct MemWs {
    rx: mpsc::Receiver<WsMessage>,
    tx: mpsc::Sender<WsMessage>,
}

/// The reading half.
pub(crate) struct MemRead(pub(crate) mpsc::Receiver<WsMessage>);
/// The writing half.
pub(crate) struct MemWrite(pub(crate) mpsc::Sender<WsMessage>);

impl WsRead for MemRead {
    async fn recv(&mut self) -> Option<WsMessage> {
        self.0.recv().await
    }
}

impl WsWrite for MemWrite {
    async fn send(&mut self, m: WsMessage) -> std::io::Result<()> {
        self.0.send(m).await.map_err(|_| std::io::Error::other("closed"))
    }
    async fn close(&mut self, _reason: &str, _policy_violation: bool) {}
}

impl WebSocket for MemWs {
    type Reader = MemRead;
    type Writer = MemWrite;
    fn split(self) -> (MemRead, MemWrite) {
        (MemRead(self.rx), MemWrite(self.tx))
    }
}

/// A connected pair: what one sends the other receives.
pub(crate) fn pair() -> (MemWs, MemWs) {
    let (a_tx, b_rx) = mpsc::channel(1024);
    let (b_tx, a_rx) = mpsc::channel(1024);
    (MemWs { rx: a_rx, tx: a_tx }, MemWs { rx: b_rx, tx: b_tx })
}

/// A client of a stream: sends and reads what a browser would.
pub(crate) struct Client {
    pub tx: mpsc::Sender<WsMessage>,
    pub rx: mpsc::Receiver<WsMessage>,
    /// Events passed over while waiting for another.
    pub held: Vec<serde_json::Value>,
    /// Binary messages (pictures and sound) seen.
    pub binaries: usize,
}

impl Client {
    pub(crate) async fn next(&mut self, within: Duration) -> Option<WsMessage> {
        tokio::time::timeout(within, self.rx.recv()).await.ok().flatten()
    }

    /// Waits for an event of this type, holding the others for later.
    pub(crate) async fn event(&mut self, typ: &str) -> serde_json::Value {
        if let Some(i) = self.held.iter().position(|e| e["type"] == typ) {
            return self.held.remove(i);
        }
        loop {
            let m = self.next(Duration::from_secs(20)).await.unwrap_or_else(|| panic!("no {typ:?} event"));
            if m.kind == WsKind::Binary {
                self.binaries += 1;
                continue;
            }
            if let Ok(e) = serde_json::from_slice::<serde_json::Value>(&m.data) {
                if e["type"] == typ {
                    return e;
                }
                self.held.push(e);
            }
        }
    }

    /// Waits for a binary message that starts with this byte.
    pub(crate) async fn binary_starting(&mut self, first: u8) -> Vec<u8> {
        loop {
            let m = self.next(Duration::from_secs(20)).await.unwrap_or_else(|| panic!("no 0x{first:02x} message"));
            if m.kind == WsKind::Text {
                if let Ok(e) = serde_json::from_slice::<serde_json::Value>(&m.data) {
                    self.held.push(e);
                }
                continue;
            }
            self.binaries += 1;
            if m.data.first() == Some(&first) {
                return m.data;
            }
        }
    }

    /// Waits a second and says whether an event of this type came.
    pub(crate) async fn saw_event(&mut self, typ: &str) -> bool {
        let end = tokio::time::Instant::now() + Duration::from_secs(1);
        while let Ok(Some(m)) = tokio::time::timeout_at(end, self.rx.recv()).await {
            if m.kind == WsKind::Binary {
                self.binaries += 1;
            } else if let Ok(e) = serde_json::from_slice::<serde_json::Value>(&m.data) {
                self.held.push(e);
            }
        }
        self.held.iter().any(|e| e["type"] == typ)
    }

    pub(crate) async fn text(&self, s: &str) {
        let _ = self.tx.send(WsMessage { kind: WsKind::Text, data: s.as_bytes().to_vec() }).await;
    }

    pub(crate) async fn binary(&self, b: &[u8]) {
        let _ = self.tx.send(WsMessage { kind: WsKind::Binary, data: b.to_vec() }).await;
    }
}

/// Connects a client to a game's stream and says hello with these codecs.
pub(crate) fn dial(s: &Arc<Session>, video: &str, audio: &str) -> Client {
    let hello = Hello { kind: "hello".into(), v: STREAM_VERSION, video: vec![video.into()], audio: vec![audio.into()], ..Hello::default() };
    dial_hello(s, &serde_json::to_string(&hello).unwrap())
}

/// Connects a client and sends this text as its first message.
pub(crate) fn dial_hello(s: &Arc<Session>, first: &str) -> Client {
    let (client, server) = pair();
    let s = s.clone();
    tokio::spawn(async move { s.serve_stream(server, false).await });
    let (ctx, crx) = client.split();
    let c = Client { tx: crx.0, rx: ctx.0, held: Vec::new(), binaries: 0 };
    // Queued before this returns, so nothing the caller sends can come ahead of it.
    let _ = c.tx.try_send(WsMessage { kind: WsKind::Text, data: first.as_bytes().to_vec() });
    c
}

/// One pad state for a player.
pub(crate) fn input(port: u8, buttons: u16) -> Vec<u8> {
    let mut b = vec![0u8; ipc::INPUT_SIZE];
    b[0] = port;
    b[1..3].copy_from_slice(&buttons.to_le_bytes());
    b
}
