// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Claiming stdout on Unix.

use std::fs::File;
use std::io;
use std::os::fd::FromRawFd;

/// Moves the protocol pipe to a descriptor of its own and points stdout at stderr. Cores print to
/// stdout, and one `printf` on the pipe would end the game.
pub fn claim_stdout() -> io::Result<File> {
    // SAFETY: plain integer arguments; the new descriptor is close-on-exec from the start.
    let fd = unsafe { libc::fcntl(1, libc::F_DUPFD_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fd was just returned by fcntl and nothing else owns it; this owns it from here, so
    // it is closed again if the next step fails.
    let ipc = unsafe { File::from_raw_fd(fd) };
    dup_onto(2, 1)?;
    Ok(ipc)
}

/// macOS has no dup3.
#[cfg(target_os = "macos")]
fn dup_onto(from: i32, to: i32) -> io::Result<()> {
    // SAFETY: plain integer arguments.
    if unsafe { libc::dup2(from, to) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(target_os = "macos"))]
fn dup_onto(from: i32, to: i32) -> io::Result<()> {
    // SAFETY: plain integer arguments.
    if unsafe { libc::dup3(from, to, 0) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    /// Both ways a C library finds stdout: writing to descriptor 1 at once.
    pub(crate) fn print_from_c(s: &str) {
        // SAFETY: s is a valid buffer of the length given.
        let _ = unsafe { libc::write(1, s.as_ptr().cast(), s.len()) };
    }

    /// A core that prints must not reach the protocol pipe. The test starts itself again, claims
    /// stdout there and then prints the way C code does.
    #[test]
    fn printing_cannot_reach_the_protocol() {
        use std::io::Write;
        if std::env::var("WITTYPLAY_STDOUT_CHILD").as_deref() == Ok("1") {
            let mut out = match super::claim_stdout() {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("claim: {e}");
                    std::process::exit(1);
                }
            };
            print_from_c("noise");
            if let Err(e) = out.write_all(b"protocol") {
                eprintln!("write: {e}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["printing_cannot_reach_the_protocol", "--nocapture"])
            .env("WITTYPLAY_STDOUT_CHILD", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        // The harness prints its own header before the test runs; what the pipe got after it must be
        // the protocol alone.
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.ends_with("protocol"), "the pipe received {stdout:?}");
        assert!(!stdout.contains("noise"), "the pipe received {stdout:?}");
    }
}
