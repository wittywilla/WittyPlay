// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Starting the game runner, boxed in the way every game's is.

use std::io;
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Stdio};

use crate::sandbox;

/// A started runner process. Nothing has been loaded yet: it waits for a load command on `stdin`.
pub struct Runner {
    /// The process.
    pub child: Child,
    /// Where commands go.
    pub stdin: ChildStdin,
    /// Where messages come from.
    pub stdout: ChildStdout,
    /// What it says on its error stream.
    pub stderr: ChildStderr,
    /// What the sandbox holds on to (the Windows job): keep it until the runner has gone, as closing
    /// it ends the runner.
    pub job: wittyplay_hostsandbox::Job,
}

/// Starts one runner with its sandbox on. Sessions start theirs here, and so does the module's
/// check tool, so what is tested is what the server runs.
pub fn start_runner(program: &str, args: &[String], save_dir: &Path, memory_mb: i64) -> io::Result<Runner> {
    let mut all: Vec<String> = args.to_vec();
    all.extend(["-save".into(), save_dir.to_string_lossy().into_owned(), "-memory-mb".into(), memory_mb.to_string()]);
    match spawn(program, &all, save_dir, memory_mb, true) {
        Err((e, true)) => {
            // Some systems allow a namespace and then refuse what a private folder takes.
            tracing::info!("sandbox: a private shared memory folder isn't possible here; using the system's: {e}");
            spawn(program, &all, save_dir, memory_mb, false).map_err(|(e, _)| e)
        }
        Err((e, false)) => Err(e),
        Ok(r) => Ok(r),
    }
}

/// The command for a runner, with what a core asked for by name (a private shared memory folder, a
/// home folder) and nothing else.
fn prepare(program: &str, all: &[String], save_dir: &Path, try_private: bool) -> sandbox::Prepared {
    let want_private = try_private && all.iter().any(|a| a == "-shared-memory");
    let mut p = sandbox::command(program, all, save_dir, want_private);
    if all.iter().any(|a| a == "-own-home") {
        // A core that keeps its files under the home folder has that in its save folder, the one
        // place it can write and where its saves belong.
        p.cmd.env("HOME", save_dir);
    }
    p
}

/// Starts the runner, and says with an error whether a private shared memory folder was asked for.
fn spawn(program: &str, all: &[String], save_dir: &Path, memory_mb: i64, try_private: bool) -> Result<Runner, (io::Error, bool)> {
    let mut p = prepare(program, all, save_dir, try_private);
    let private = p.private_shm;
    p.cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let fail = |e: io::Error| (io::Error::new(e.kind(), format!("starting the game runner: {e}")), private);
    let mut child = wittyplay_hostsandbox::spawn(p.cmd).map_err(fail)?;
    // The job comes after the start: the runner loads nothing until told to, so nothing has run
    // outside it.
    let (job, warnings) = wittyplay_hostsandbox::lock_down(child.id(), memory_mb);
    for w in warnings {
        tracing::warn!("sandbox: the job object: {w}");
    }
    let stdin = child.stdin.take().ok_or_else(|| (io::Error::other("no stdin"), private))?;
    let stdout = child.stdout.take().ok_or_else(|| (io::Error::other("no stdout"), private))?;
    let stderr = child.stderr.take().ok_or_else(|| (io::Error::other("no stderr"), private))?;
    Ok(Runner { child, stdin, stdout, stderr, job })
}

/// Ends the runner and anything it started: the process group on Unix, and on Windows the process,
/// whose job takes anything it started along. No tool is run for it.
pub fn kill_runner(pid: u32) {
    wittyplay_hostsandbox::kill_tree(pid);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn env_of(p: &sandbox::Prepared, key: &str) -> Option<String> {
        p.cmd.get_envs().filter(|(k, _)| *k == key).last().and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
    }

    /// What a core asks for by name reaches its runner, and nothing else gets it. Only how it was
    /// started is looked at.
    #[test]
    fn what_a_runner_is_started_with() {
        let save = tempfile::tempdir().unwrap();
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let plain = prepare("true", &args(&[]), save.path(), true);
        assert_eq!(env_of(&plain, "HOME").as_deref(), Some("/nonexistent"), "an ordinary core has another home folder");
        assert_eq!(env_of(&plain, "WITTYPLAY_PRIVATE_SHM"), None, "an ordinary core was told to make private shared memory");
        assert!(!plain.private_shm);
        let own = prepare("true", &args(&["-own-home"]), save.path(), true);
        assert_eq!(env_of(&own, "HOME").as_deref(), save.path().to_str(), "a core that asked for a home folder has another");
        let private = prepare("true", &args(&["-shared-memory"]), save.path(), true);
        #[cfg(target_os = "linux")]
        if wittyplay_hostsandbox::namespaces_allowed() {
            assert!(private.private_shm);
            assert_eq!(env_of(&private, "WITTYPLAY_PRIVATE_SHM").as_deref(), Some("1"), "the runner wasn't told it has a mount namespace");
        }
        // The retry without one asks for none, even for a core that wants it.
        assert!(!prepare("true", &args(&["-shared-memory"]), save.path(), false).private_shm);
        let _ = private;
    }

    /// A runner started as a core's host is: it reads the load, replies, and the group kill takes it
    /// down with what it started, with no tool run to do it.
    #[test]
    fn start_and_kill_a_runner() {
        let save = tempfile::tempdir().unwrap();
        // `sh -c` takes the runner's own arguments (-save, -memory-mb) as unused positional ones;
        // GNU `sleep` would refuse them as options and end at once.
        let args = ["-c".to_string(), "sleep 30".to_string(), "runner".to_string()];
        let mut r = start_runner("sh", &args, save.path(), 64).unwrap_or_else(|e| panic!("{e}"));
        let pid = r.child.id();
        assert!(r.child.try_wait().unwrap().is_none());
        kill_runner(pid);
        let st = r.child.wait().unwrap();
        assert!(!st.success());
    }
}
