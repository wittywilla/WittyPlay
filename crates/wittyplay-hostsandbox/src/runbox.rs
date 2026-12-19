// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The server's part of boxing a runner in, as the Go `stream` package did when it started one:
//! the Linux namespaces, parent-death signal and capability, the process-group kill, the Windows
//! job object and the priority raise. The stream crate may not use unsafe code, so each of these
//! is a small function here.
//!
//! The Go set a low-integrity token on the new process (`CreateProcessAsUser`), which the standard
//! library's `Command` cannot do. Here the server labels the save folder (`lowlabel`) and sets
//! [`LOW_INTEGRITY_ENV`] for the runner, whose [`apply`](crate::apply) then lowers its own token
//! before any core is loaded: the same token, a moment later, and still before anything untrusted runs.

use std::io;
use std::process::{Child, Command};

/// Set (to `1`) in a Windows runner's environment by the server when the save folder carries the
/// low-integrity label, so the runner lowers its own token. Without the label the runner would be
/// unable to write its saves, so it keeps normal integrity, as the Go did.
pub const LOW_INTEGRITY_ENV: &str = "WITTYPLAY_LOW_INTEGRITY";

/// What [`confine_child`] set up for a runner about to be started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Boxed {
    /// The runner gets fresh user, network and IPC namespaces (Linux, where the system allows).
    pub namespaces: bool,
    /// It also has a mount namespace of its own and the capability to mount in it, for a private
    /// shared memory folder.
    pub private_shm: bool,
}

/// Makes a runner's `Command` die with the server and be in a group of its own, so that killing it
/// reaches what it started. On Linux it also asks for fresh namespaces (no network interfaces
/// except a dead loopback, no sight of other processes' shared memory) where unprivileged user
/// namespaces are allowed, which is tried rather than assumed, and, when `want_private_shm`,
/// a mount namespace and the `CAP_SYS_ADMIN` ambient capability.
///
/// Start the command with [`spawn`], not `Command::spawn`.
pub fn confine_child(cmd: &mut Command, want_private_shm: bool) -> Boxed {
    imp::confine_child(cmd, want_private_shm)
}

/// Starts the command. On Linux the parent-death signal follows the thread that started the
/// child, so a thread that ends (a pool thread going idle) would kill the runner; so the child is
/// started from a thread that lives as long as the process. Elsewhere it is `Command::spawn`.
pub fn spawn(cmd: Command) -> io::Result<Child> {
    imp::spawn(cmd)
}

/// Whether this system lets the server start a process in a new user namespace.
pub fn namespaces_allowed() -> bool {
    imp::namespaces_allowed()
}

/// Ends a runner and anything it started: the whole process group on Unix, and the process
/// on Windows (its job takes anything it started along). It shells out to nothing. A `pid` of 0
/// does nothing.
pub fn kill_tree(pid: u32) {
    imp::kill_tree(pid);
}

/// What the Windows job object holds on to: closing it ends the runner. Empty elsewhere.
#[derive(Debug, Default)]
pub struct Job {
    #[cfg(windows)]
    _handle: Option<imp::JobHandle>,
}

impl Job {
    /// Lets go of the job: on Windows that ends anything still in it. Dropping it does the same.
    pub fn close(self) {}
}

/// Puts a started runner in a job: it dies with the server, can't use more than `memory_mb`
/// (none when 0 or less), and can't start other programs (one active process, nothing breaks
/// away). The runner loads nothing until told to, so nothing has run outside the job. Returns the
/// job to keep until the runner has gone, and every step that failed (the others still applied).
/// Elsewhere there is nothing to do.
pub fn lock_down(pid: u32, memory_mb: i64) -> (Job, Vec<io::Error>) {
    imp::lock_down(pid, memory_mb)
}

/// Tells how many games are playing now. On Windows this process is above normal priority while
/// any is, since it carries every frame from the runner to the encoder and on to the network, and
/// goes back to what it had once the last ends. A process may always do this for itself. Elsewhere
/// the priority is left alone: a process can't raise its own back once it's lowered.
pub fn games_playing(n: usize) {
    imp::games_playing(n);
}

#[cfg(unix)]
#[path = "runbox_unix_common.rs"]
mod unix_common;

#[cfg(target_os = "linux")]
#[path = "runbox_linux.rs"]
mod imp;

#[cfg(all(unix, not(target_os = "linux")))]
#[path = "runbox_unix.rs"]
mod imp;

#[cfg(windows)]
#[path = "runbox_windows.rs"]
mod imp;

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::{Boxed, Job};
    use std::io;
    use std::process::{Child, Command};

    pub(super) fn confine_child(_cmd: &mut Command, _p: bool) -> Boxed {
        Boxed::default()
    }
    pub(super) fn spawn(mut cmd: Command) -> io::Result<Child> {
        cmd.spawn()
    }
    pub(super) fn namespaces_allowed() -> bool {
        false
    }
    pub(super) fn kill_tree(_pid: u32) {}
    pub(super) fn lock_down(_pid: u32, _m: i64) -> (Job, Vec<io::Error>) {
        (Job::default(), Vec::new())
    }
    pub(super) fn games_playing(_n: usize) {}
}

#[cfg(all(test, unix))]
mod unix_tests {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::{confine_child, kill_tree, spawn};

    fn gone(pid: u32) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
        r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    /// A runner and what it started both end when the group is killed, without any tool shelled to.
    #[test]
    fn killing_a_runner_ends_what_it_started() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 60 & echo $!; wait"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        confine_child(&mut cmd, false);
        let mut child = spawn(cmd).unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        let grandchild: u32 = line.trim().parse().unwrap();
        kill_tree(child.id());
        let _ = child.wait();
        let t = Instant::now();
        while !gone(grandchild) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(grandchild), "what the runner started kept running");
    }

    #[test]
    fn a_pid_of_zero_or_one_kills_nothing() {
        kill_tree(0);
        kill_tree(1);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use std::process::{Command, Stdio};

    use super::{confine_child, namespaces_allowed, spawn};

    fn run(private: bool) -> (super::Boxed, String) {
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "readlink /proc/self/ns/net /proc/self/ns/ipc /proc/self/ns/mnt; id -u; grep -E '^(CapEff|CapAmb)' /proc/self/status",
        ])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let boxed = confine_child(&mut cmd, private);
        let out = spawn(cmd).unwrap().wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        (boxed, String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn ns(name: &str) -> String {
        std::fs::read_link(format!("/proc/self/ns/{name}")).unwrap().to_string_lossy().into_owned()
    }

    /// An ordinary core gets new network and IPC namespaces, its own id, no mount namespace and no
    /// capability; a core that asked for a private shared memory folder gets the mount namespace and
    /// the ambient capability to mount in it.
    #[test]
    fn a_runner_gets_fresh_namespaces_and_only_asked_for_capabilities() {
        if !namespaces_allowed() {
            eprintln!("SKIPPED: user namespaces are not allowed here");
            return;
        }
        let (boxed, out) = run(false);
        assert!(boxed.namespaces && !boxed.private_shm);
        let lines: Vec<&str> = out.lines().collect();
        assert_ne!(lines[0], ns("net"), "the runner shares the network namespace");
        assert_ne!(lines[1], ns("ipc"));
        assert_eq!(lines[2], ns("mnt"), "an ordinary core got a mount namespace");
        // SAFETY: getuid cannot fail.
        assert_eq!(lines[3], unsafe { libc::getuid() }.to_string());
        assert!(lines[5].ends_with("0000000000000000"), "an ordinary core got an ambient capability: {}", lines[5]);

        let (boxed, out) = run(true);
        assert!(boxed.private_shm);
        let lines: Vec<&str> = out.lines().collect();
        assert_ne!(lines[2], ns("mnt"), "no mount namespace for a private shared memory folder");
        let amb = u64::from_str_radix(lines[5].rsplit('\t').next().unwrap().trim(), 16).unwrap();
        assert_eq!(amb, 1 << 21, "the ambient capability is CAP_SYS_ADMIN only");
    }

    /// A runner whose server's starting thread ends is not killed by it: it is the server ending
    /// that does.
    #[test]
    fn a_runner_outlives_the_thread_that_asked_for_it() {
        let child = std::thread::spawn(|| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "sleep 1"]).stdin(Stdio::null());
            confine_child(&mut cmd, false);
            spawn(cmd).unwrap()
        })
        .join()
        .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{:?}", out.status);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod darwin_tests {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// A runner whose core asked to be traced by its parent, as one PlayStation core does on a Mac,
    /// keeps running in the environment a runner gets: nothing signals it, so it never stops to wait
    /// for a parent that won't let it go on.
    #[test]
    fn a_traced_runner_keeps_running() {
        if std::env::var("WITTYPLAY_TRACED_CHILD").as_deref() == Ok("1") {
            // SAFETY: PT_TRACE_ME takes no pointer and only marks this process as traced.
            if unsafe { libc::ptrace(libc::PT_TRACE_ME, 0, std::ptr::null_mut(), 0) } != 0 {
                std::process::exit(3);
            }
            let stop = Instant::now() + Duration::from_secs(2);
            let mut sink = Vec::new();
            while Instant::now() < stop {
                sink = vec![0u8; 1 << 20];
            }
            std::hint::black_box(&sink);
            std::process::exit(0);
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["a_traced_runner_keeps_running", "--exact", "--nocapture"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", "/nonexistent")
            .env("WITTYPLAY_TRACED_CHILD", "1")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let t = Instant::now();
        loop {
            if let Some(st) = child.try_wait().unwrap() {
                assert!(st.success(), "{st:?}");
                return;
            }
            if t.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("a traced runner stopped in a runner's environment");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
