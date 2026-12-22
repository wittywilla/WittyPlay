// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Unix systems that aren't Linux (macOS, FreeBSD): resource limits and a lower priority.

use std::io;

use crate::{Error, Limits};

/// Has nothing to do here: what [`apply`] sets holds for the whole process.
pub fn confine(_l: &Limits) -> Result<(), Error> {
    Ok(())
}

fn setrlimit(resource: i32, cur: libc::rlim_t, max: libc::rlim_t) -> io::Result<()> {
    let r = libc::rlimit { rlim_cur: cur, rlim_max: max };
    // SAFETY: r is a valid rlimit that lives through the call.
    if unsafe { libc::setrlimit(resource as _, &r) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[allow(clippy::unnecessary_cast)] // the RLIMIT_* type differs between systems
/// Sets what every Unix has: resource limits and a lower priority.
pub fn apply(l: &Limits) -> Result<(), Error> {
    let _ = setrlimit(libc::RLIMIT_CORE as i32, 0, 0);
    if l.memory_mb > 0 {
        let data = ((l.memory_mb as u64) << 20) as libc::rlim_t;
        let _ = setrlimit(libc::RLIMIT_DATA as i32, data, data);
        let a = l.address_limit() as libc::rlim_t;
        let _ = setrlimit(libc::RLIMIT_AS as i32, a, a);
    }
    more_limits(l);
    // A lower priority is a courtesy to the machine, not part of the wall.
    // SAFETY: plain integer arguments.
    let _ = unsafe { libc::setpriority(libc::PRIO_PROCESS as _, 0, 5) };
    Ok(())
}

/// FreeBSD's jails take root and Capsicum takes away opening files by name, so a runner can't have
/// either. These are what an ordinary account can give up for good: starting programs, and any new
/// socket, as there's no room for its buffers. A graphics driver may need a socket to reach a
/// display.
#[cfg(target_os = "freebsd")]
fn more_limits(l: &Limits) {
    const RLIMIT_NPROC: i32 = 7;
    const RLIMIT_SBSIZE: i32 = 9;
    const RLIMIT_NPTS: i32 = 11;
    let _ = setrlimit(RLIMIT_NPROC, 0, 0);
    let _ = setrlimit(RLIMIT_NPTS, 0, 0);
    if !l.gpu {
        let _ = setrlimit(RLIMIT_SBSIZE, 0, 0);
    }
}

/// Has nothing to add on a Mac: the server starts a runner inside `sandbox-exec`. Nor on a system
/// this project doesn't ship to.
#[cfg(not(target_os = "freebsd"))]
fn more_limits(_l: &Limits) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a runner gives up on FreeBSD, tried from inside one. Root isn't held to the limit on
    /// programs.
    #[cfg(target_os = "freebsd")]
    #[test]
    fn freebsd_runner_limits() {
        use std::process::Command;
        if std::env::var("WITTYPLAY_LIMITS_CHILD").as_deref() == Ok("1") {
            let save = tempfile::tempdir().unwrap();
            apply(&Limits { save_dir: save.path().into(), ..Limits::default() }).unwrap();
            for domain in [libc::AF_INET, libc::AF_UNIX] {
                // SAFETY: plain integer arguments; a returned descriptor is closed at once.
                let fd = unsafe { libc::socket(domain, libc::SOCK_STREAM, 0) };
                if fd >= 0 {
                    // SAFETY: fd was just returned by socket.
                    unsafe { libc::close(fd) };
                    eprintln!("SOCKET");
                }
            }
            // SAFETY: geteuid has no arguments or preconditions.
            if unsafe { libc::geteuid() } != 0 && Command::new("/bin/sh").args(["-c", "exit 0"]).status().is_ok() {
                eprintln!("PROGRAM");
            }
            return;
        }
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["freebsd_runner_limits", "--nocapture"])
            .env("WITTYPLAY_LIMITS_CHILD", "1")
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{text}");
        for bad in ["SOCKET", "PROGRAM"] {
            assert!(!text.contains(&format!("{bad}\n")), "{bad} got through:\n{text}");
        }
    }

    #[test]
    fn apply_with_no_limits_succeeds() {
        // Only the priority changes, and an ordinary process may always lower its own.
        apply(&Limits::default()).unwrap();
    }
}
