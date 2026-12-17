// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Test-loading a core file in a runner boxed in exactly as a game's is.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wittyplay_ipc as ipc;

use crate::session::Session;
use crate::{runner, sandbox, truncate};

/// How long a core gets to load. A big core on a slow disk takes seconds, and a virus scanner
/// looking at a new library on a busy machine was seen taking most of a minute. A hang costs only
/// the wait.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(120);

/// It loaded far enough to say no, or isn't a core.
pub const PROBE_REFUSED: &str = "refused";
/// It crashed.
pub const PROBE_CRASHED: &str = "crashed";
/// It didn't finish in time.
pub const PROBE_HUNG: &str = "hung";
/// It wrote something that isn't the protocol.
pub const PROBE_INVALID: &str = "invalid";
/// Our side: the runner couldn't start.
pub const PROBE_RUNNER: &str = "runner";

/// Test-loads one core file.
#[derive(Debug, Clone, Default)]
pub struct ProbeOptions {
    /// `wittyplay-game-runner`: this is a question for our own runner.
    pub runner: String,
    /// The core's file.
    pub core: String,
    /// The system folder.
    pub system_dir: String,
    /// An empty folder, the only one the runner may write to.
    pub work_dir: PathBuf,
    /// Zero means [`PROBE_TIMEOUT`].
    pub timeout: Duration,
    /// Zero means 2048.
    pub memory_mb: i64,
}

/// A successful test-load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeResult {
    /// What the core said about itself.
    pub probe: ipc::Probe,
    /// A sandbox layer this machine couldn't apply, if any.
    pub sandbox_note: String,
}

/// Says, in words for people, why a core failed its test-load.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct ProbeError {
    /// One of the `PROBE_*` words.
    pub kind: &'static str,
    /// The sentence.
    pub reason: String,
}

fn perr(kind: &'static str, reason: impl Into<String>) -> ProbeError {
    ProbeError { kind, reason: reason.into() }
}

/// Keeps the start of what a process writes and drops the rest.
struct Capped {
    b: Vec<u8>,
    left: usize,
}

enum Answer {
    Probe(ipc::Probe),
    Err(ProbeError),
    /// The pipe ended with nothing said.
    Nothing,
}

/// Kills the runner when the test is dropped before it ends, as a cancelled one is.
struct Killer {
    pid: u32,
    armed: bool,
}

impl Drop for Killer {
    fn drop(&mut self) {
        if self.armed {
            runner::kill_runner(self.pid);
        }
    }
}

/// Test-loads a core in a runner process boxed in exactly as a game's is, and reports what it says
/// about itself. Nothing the core does can reach this process: a crash is an exit code, a hang is a
/// timeout, and anything it writes is read as hostile through the same size limits a game's frames
/// get. Dropping the returned future cancels the test and ends the runner.
pub async fn probe(opt: ProbeOptions) -> Result<ProbeResult, ProbeError> {
    let timeout = if opt.timeout.is_zero() { PROBE_TIMEOUT } else { opt.timeout };
    let memory = if opt.memory_mb <= 0 { 2048 } else { opt.memory_mb };
    if opt.runner.is_empty() {
        return Err(perr(PROBE_RUNNER, "the game runner (wittyplay-game-runner) is missing from this install, so nothing can be tested"));
    }
    let why = sandbox::path_too_long(&opt.work_dir.to_string_lossy(), &opt.core);
    if !why.is_empty() {
        return Err(perr(PROBE_RUNNER, why));
    }
    if let Err(e) = std::fs::create_dir_all(&opt.work_dir) {
        return Err(perr(PROBE_RUNNER, format!("a folder to test the core in couldn't be made: {e}")));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&opt.work_dir, std::fs::Permissions::from_mode(0o700));
    }
    let r = runner::start_runner(&opt.runner, &[], &opt.work_dir, memory)
        .map_err(|e| perr(PROBE_RUNNER, format!("the game runner couldn't start: {e}")))?;
    let pid = r.child.id();
    let mut guard = Killer { pid, armed: true };
    let stderr = Arc::new(Mutex::new(Capped { b: Vec::new(), left: 1 << 16 }));
    let se = stderr.clone();
    let mut err_pipe = r.stderr;
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = err_pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut c = se.lock().unwrap_or_else(|e| e.into_inner());
            let take = n.min(c.left);
            c.b.extend_from_slice(&buf[..take]);
            c.left -= take;
        }
    });
    let load = serde_json::to_vec(&ipc::Load {
        core: opt.core.clone(),
        system: opt.system_dir.clone(),
        save: opt.work_dir.to_string_lossy().into_owned(),
        ..ipc::Load::default()
    })
    .unwrap_or_default();
    let (atx, arx) = tokio::sync::oneshot::channel::<Answer>();
    let stdout = r.stdout;
    std::thread::spawn(move || {
        let _ = atx.send(read_probe(stdout));
    });
    let mut stdin = r.stdin;
    let _ = ipc::write(&mut stdin, ipc::CMD_PROBE, &[&load]);
    let _ = stdin.flush();
    let mut child = r.child;
    let _job = r.job; // closing it ends the runner, so it is kept until the runner has gone
    let log_err = || stderr.lock().map(|c| String::from_utf8_lossy(&c.b).into_owned()).unwrap_or_default();

    let got = match tokio::time::timeout(timeout, arx).await {
        Ok(Ok(a)) => a,
        Ok(Err(_)) => Answer::Nothing,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            guard.armed = false;
            let out = log_err();
            if !out.is_empty() {
                tracing::info!(runner = %truncate(&out, 2000), "a core hung in its test-load");
            }
            return Err(perr(PROBE_HUNG, format!("It didn't finish loading within {} seconds, so it was stopped.", timeout.as_secs())));
        }
    };
    drop(stdin);
    if let Answer::Probe(p) = got {
        // It has said what it had to say, and may take a moment to close.
        let waited = tokio::task::spawn_blocking(move || {
            let (tx, rx) = std::sync::mpsc::channel();
            let pid = child.id();
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = tx.send(());
            });
            if rx.recv_timeout(Duration::from_secs(3)).is_err() {
                runner::kill_runner(pid);
                let _ = rx.recv();
            }
        })
        .await;
        let _ = waited;
        guard.armed = false;
        return Ok(ProbeResult { probe: p, sandbox_note: sandbox_note(&log_err()) });
    }
    let _ = child.kill();
    let status = child.wait();
    guard.armed = false;
    let out = log_err();
    if !out.is_empty() {
        tracing::info!(runner = %truncate(&out, 2000), "a core failed its test-load");
    }
    match got {
        Answer::Err(e) => Err(e),
        _ => Err(perr(
            PROBE_CRASHED,
            format!("It crashed while loading{}. The server is fine; only the test process stopped.", exit_detail(status.ok())),
        )),
    }
}

/// Waits for the one message that matters. The reader's own limits apply, so a core that writes
/// junk to its output fails here rather than confusing anything.
fn read_probe<R: Read>(r: R) -> Answer {
    let mut rd = ipc::Reader::new(r);
    loop {
        let (t, p) = match rd.read_message() {
            Ok(x) => x,
            Err(ipc::Error::Io(_)) => return Answer::Nothing,
            Err(_) => {
                return Answer::Err(perr(PROBE_INVALID, "It wrote something the runner's protocol doesn't allow, so it was stopped."));
            }
        };
        match t {
            ipc::MSG_PROBE => {
                return match serde_json::from_slice::<ipc::Probe>(p) {
                    Ok(out) => Answer::Probe(out),
                    Err(_) => Answer::Err(perr(PROBE_INVALID, "Its answer couldn't be read, so it was stopped.")),
                };
            }
            ipc::MSG_ERROR => return Answer::Err(perr(PROBE_REFUSED, explain_load_error(&String::from_utf8_lossy(p)))),
            _ => {}
        }
    }
}

/// Turns what a system loader says into what it means here.
pub fn explain_load_error(msg: &str) -> String {
    let msg = if msg.len() > 400 {
        let mut n = 400;
        while !msg.is_char_boundary(n) {
            n -= 1;
        }
        &msg[..n]
    } else {
        msg
    };
    let lower = msg.to_lowercase();
    let has = |s: &str| lower.contains(s);
    if has("is not a libretro core") {
        format!("This isn't a libretro core: {msg}")
    } else if has("api version") {
        format!("It's built for a libretro version this server doesn't speak: {msg}")
    } else if has("not a valid win32")
        || has("wrong elf class")
        || has("invalid elf header")
        || has("mach-o")
        || (has("cannot open shared object file: no such file") && has("opening core"))
    {
        format!(
            "It couldn't be opened on this server. It may be built for another kind of computer, or it may need a library this server doesn't have: {msg}"
        )
    } else if has("specified module could not be found") || has("cannot open shared object") {
        format!("It needs another library that this server doesn't have: {msg}")
    } else if has("failed to map segment") || has("operation not permitted") {
        format!("The system wouldn't let it load. The data folder may be on a drive that doesn't allow running programs: {msg}")
    } else {
        format!("It couldn't be loaded: {msg}")
    }
}

/// Names the way a process ended, tidily. Windows reports a crash as a status code that only makes
/// sense in hex.
fn exit_detail(st: Option<ExitStatus>) -> String {
    let Some(st) = st else { return String::new() };
    match st.code() {
        Some(code) if code > 0xffff => format!(" (status 0x{:x})", code as u32),
        _ => format!(" ({st})"),
    }
}

/// Finds the line the runner writes when a layer couldn't apply.
pub fn sandbox_note(stderr: &str) -> String {
    for line in stderr.split('\n') {
        if line.starts_with("sandbox: ") {
            return truncate(line, 300).trim().to_string();
        }
    }
    String::new()
}

impl Session {
    /// Says why a game ended by itself, or "" when it was simply stopped.
    pub fn failure(&self) -> String {
        self.exit_err.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
    }
}

impl crate::session::Manager {
    /// Counts the games running with this core file. On Windows a loaded file can't be deleted, and
    /// nobody wants a game pulled out from under them.
    pub fn using_core(&self, path: &str) -> usize {
        self.inner.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().filter(|s| s.opt.core == path).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use std::time::Instant;

    async fn probe_core(core: &std::path::Path, timeout: Duration) -> Option<Result<ProbeResult, ProbeError>> {
        let runner = match testkit::runner() {
            Ok(r) => r.clone(),
            Err(e) => {
                testkit::skip(&format!("no runner: {e}"));
                return None;
            }
        };
        let work = tempfile::tempdir().unwrap();
        let sys = tempfile::tempdir().unwrap();
        Some(
            probe(ProbeOptions {
                runner,
                core: core.to_string_lossy().into_owned(),
                work_dir: work.path().join("box"),
                system_dir: sys.path().to_string_lossy().into_owned(),
                timeout,
                ..ProbeOptions::default()
            })
            .await,
        )
    }

    /// A good core reports itself.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_good_core_reports_itself() {
        let Some((_d, core)) = testkit::fake_core("") else { return };
        let Some(r) = probe_core(&core, Duration::from_secs(20)).await else { return };
        let res = r.expect("a good core loads");
        assert_eq!(res.probe.name, "WittyPlay fake core");
        assert!(
            res.probe.extensions.contains(&"wittytest".to_string()) && res.probe.extensions.contains(&"fake".to_string()),
            "{:?}",
            res.probe.extensions
        );
    }

    async fn fails_as(variant: &str, kinds: &[&str], timeout: Duration, says: &str) {
        let Some((_d, core)) = testkit::fake_core(variant) else { return };
        let start = Instant::now();
        let Some(r) = probe_core(&core, timeout).await else { return };
        let e = r.expect_err("it should have failed plainly");
        assert!(kinds.contains(&e.kind), "got {}: {}", e.kind, e.reason);
        assert!(says.is_empty() || e.reason.contains(says), "got {}: {}", e.kind, e.reason);
        assert!(start.elapsed() < timeout + Duration::from_secs(10), "that took {:?}", start.elapsed());
    }

    /// A core that crashes when started is a crash, with words.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_that_crashes_when_started_is_a_crash() {
        fails_as("crash-init", &[PROBE_CRASHED], Duration::from_secs(90), "crashed").await;
    }

    /// A core that hangs when started is stopped.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_that_hangs_when_started_is_stopped() {
        fails_as("hang-init", &[PROBE_HUNG], Duration::from_secs(2), "stopped").await;
    }

    /// A core that hangs when opened is stopped.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_that_hangs_when_opened_is_stopped() {
        fails_as("hang-open", &[PROBE_HUNG], Duration::from_secs(2), "stopped").await;
    }

    /// A library with no libretro functions is refused, and says so.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_library_that_is_not_a_core_is_refused() {
        fails_as("notacore", &[PROBE_REFUSED], Duration::from_secs(90), "libretro core").await;
    }

    /// A libretro version nobody speaks is refused, and says so.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_api_version_is_refused() {
        fails_as("wrong-api", &[PROBE_REFUSED], Duration::from_secs(90), "version").await;
    }

    /// A crash while the library opens is either a crash or a refused load, depending on the system's
    /// loader, and neither may come back as success.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_that_crashes_when_opened_never_succeeds() {
        fails_as("crash-open", &[PROBE_CRASHED, PROBE_REFUSED], Duration::from_secs(20), "").await;
    }

    /// What a hostile core reports is still just text here; cleaning it is the cores crate's job.
    #[tokio::test(flavor = "multi_thread")]
    async fn what_a_hostile_core_reports_comes_back_as_a_result() {
        let Some((_d, core)) = testkit::fake_core("hostile-names") else { return };
        let Some(r) = probe_core(&core, Duration::from_secs(20)).await else { return };
        let res = r.expect("it loads");
        assert!(res.probe.name.contains('\u{7}'), "the raw name is passed on for the cores crate to clean: {:?}", res.probe.name);
    }

    /// The runner missing is said plainly.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_runner_missing_is_said_plainly() {
        let work = tempfile::tempdir().unwrap();
        let e = probe(ProbeOptions { core: "x".into(), work_dir: work.path().to_path_buf(), ..ProbeOptions::default() }).await.unwrap_err();
        assert_eq!(e.kind, PROBE_RUNNER);
    }

    /// A runner that writes nonsense on its protocol pipe, standing in for a core that takes over
    /// stdout: what comes back is a refusal, and nothing is allocated for it.
    #[test]
    fn junk_output_is_invalid_and_an_empty_pipe_is_not_an_answer() {
        match read_probe(std::io::Cursor::new(vec![250, 255, 255, 255, 255, 1, 2, 3])) {
            Answer::Err(e) => assert_eq!(e.kind, PROBE_INVALID),
            _ => panic!("junk should be invalid"),
        }
        assert!(
            matches!(read_probe(std::io::Cursor::new(Vec::new())), Answer::Nothing),
            "an empty pipe is a process that went away, not an answer"
        );
    }

    /// Only an exit status has a detail.
    #[test]
    fn exit_detail_needs_a_status() {
        assert_eq!(exit_detail(None), "");
    }

    /// The graphics card check, through the real runner and the real sandbox, on whatever this
    /// machine has: it must answer cleanly, a card or "none" and why, never a runner that couldn't
    /// check. Several times, as the crash it guards against came on half the checks under WSL.
    #[test]
    fn the_gpu_check_answers_cleanly() {
        if cfg!(target_os = "macos") {
            testkit::skip("a Mac's check makes a window server connection CI's runners may not have");
            return;
        }
        let runner = match testkit::runner() {
            Ok(r) => r.clone(),
            Err(e) => {
                testkit::skip(&format!("no runner: {e}"));
                return;
            }
        };
        for i in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let p = crate::gpu::probe_gpu(&runner, &dir.path().join("probe"));
            assert!(!p.error.contains("could not check") && !p.again, "check {}: {p:?}", i + 1);
            assert!(!(p.name.is_empty() && p.error.is_empty()), "check {} said nothing: {p:?}", i + 1);
        }
    }

    /// A system loader's words become what they mean here, and long ones are cut.
    #[test]
    fn load_errors_are_explained() {
        assert!(explain_load_error("x is not a libretro core").starts_with("This isn't a libretro core"));
        assert!(explain_load_error("libretro api version 3").starts_with("It's built for a libretro version"));
        assert!(explain_load_error("invalid ELF header").starts_with("It couldn't be opened on this server"));
        assert!(explain_load_error("cannot open shared object file").starts_with("It needs another library"));
        assert!(explain_load_error("Operation not permitted").starts_with("The system wouldn't let it load"));
        assert!(explain_load_error("whatever").starts_with("It couldn't be loaded: "));
        assert!(explain_load_error(&"é".repeat(500)).len() < 450);
    }

    /// Only a `sandbox: ` line is a note.
    #[test]
    fn a_sandbox_note_is_found_and_cut() {
        assert_eq!(sandbox_note("a\nsandbox: no landlock\nb"), "sandbox: no landlock");
        assert_eq!(sandbox_note("nothing"), "");
        assert!(sandbox_note(&format!("sandbox: {}", "x".repeat(500))).len() <= 300);
    }
}
