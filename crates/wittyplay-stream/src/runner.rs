// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Starting the game runner, boxed in the way every game's is.

use std::io;
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};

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
}

/// Starts one runner with its sandbox on. Sessions start theirs here, and so does the module's
/// check tool, so what is tested is what the server runs.
pub fn start_runner(program: &str, args: &[String], save_dir: &Path, memory_mb: i64) -> io::Result<Runner> {
    let mut all: Vec<String> = args.to_vec();
    all.extend(["-save".into(), save_dir.to_string_lossy().into_owned(), "-memory-mb".into(), memory_mb.to_string()]);
    match spawn(program, &all, save_dir, true) {
        Err(e) if all.iter().any(|a| a == "-shared-memory") && sandbox::wrap(program, &all, save_dir, true).private_shm => {
            // Some systems allow a namespace and then refuse what a private folder takes.
            tracing::info!("sandbox: a private shared memory folder isn't possible here; using the system's: {e}");
            spawn(program, &all, save_dir, false)
        }
        other => other,
    }
}

fn spawn(program: &str, all: &[String], save_dir: &Path, try_private: bool) -> io::Result<Runner> {
    let want_private = try_private && all.iter().any(|a| a == "-shared-memory");
    let wrapped = sandbox::wrap(program, all, save_dir, want_private);
    let mut cmd = Command::new(&wrapped.program);
    cmd.args(&wrapped.args).current_dir(save_dir).env_clear();
    for (k, v) in sandbox::runner_env() {
        cmd.env(k, v);
    }
    if all.iter().any(|a| a == "-own-home") {
        // A core that keeps its files under the home folder has that in its save folder, the one
        // place it can write and where its saves belong.
        cmd.env("HOME", save_dir);
    }
    for (k, v) in &wrapped.env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    configure(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| io::Error::new(e.kind(), format!("starting the game runner: {e}")))?;
    let stdin = child.stdin.take().ok_or_else(|| io::Error::other("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| io::Error::other("no stdout"))?;
    let stderr = child.stderr.take().ok_or_else(|| io::Error::other("no stderr"))?;
    Ok(Runner { child, stdin, stdout, stderr })
}

#[cfg(unix)]
fn configure(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // In a group of its own, so that killing it reaches any children it made.
    cmd.process_group(0);
}

#[cfg(windows)]
fn configure(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(sandbox::runner_flags(false));
}

#[cfg(not(any(unix, windows)))]
fn configure(_cmd: &mut Command) {}

/// Ends the runner and anything it started. The standard library can only kill a child through
/// its handle, which the thread waiting on it owns, and has no call for a whole group, so the
/// system's own tools are asked.
pub fn kill_runner(pid: u32) {
    let quiet = |mut c: Command| {
        let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    };
    #[cfg(unix)]
    {
        let mut group = Command::new("kill");
        group.args(["-KILL", "--"]).arg(format!("-{pid}"));
        quiet(group);
        let mut one = Command::new("kill");
        one.args(["-KILL", "--"]).arg(pid.to_string());
        quiet(one);
    }
    #[cfg(windows)]
    {
        let mut c = Command::new("taskkill");
        c.args(["/F", "/T", "/PID"]).arg(pid.to_string());
        quiet(c);
    }
}
