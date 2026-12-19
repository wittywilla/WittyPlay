// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the host does to itself before it loads a core.
//!
//! The server's part (job objects, namespaces, sandbox profiles) is in the stream crate, and
//! `docs/GAMING.md` lists what each platform gets. This crate is the runner's own part: call
//! [`confine`] first thing in `main`, then [`claim_stdout`], then [`apply`] on the thread that
//! will run the core, and only then load the core.
//!
//! This is a security boundary. Every filter rule and limit here is the one the Go package had, and
//! none may be weakened to make something work.

// The system calls that box a process in (seccomp, Landlock, rlimits, handles) can't be made
// without unsafe code. Every block says why it is sound.
#![allow(unsafe_code)]

use std::fmt;
use std::io;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{PRIVATE_SHARED_MEMORY_ENV, apply, confine};

#[cfg(all(unix, not(target_os = "linux")))]
mod unix_other;
#[cfg(all(unix, not(target_os = "linux")))]
pub use unix_other::{apply, confine};

#[cfg(unix)]
mod stdout_unix;
#[cfg(unix)]
pub use stdout_unix::claim_stdout;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{apply, claim_stdout, confine, confine_worker, lower_integrity};

pub mod lowlabel;
pub mod peak;
pub mod runbox;
pub use runbox::{Boxed, Job, LOW_INTEGRITY_ENV, confine_child, games_playing, kill_tree, lock_down, namespaces_allowed, spawn};

#[cfg(feature = "runtime")]
pub mod host;

/// Limits are the boundaries a host sets for itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Limits {
    /// The only folder it may write to.
    pub save_dir: PathBuf,
    /// Memory it may use, in MiB; 0 for no limit.
    pub memory_mb: i64,
    /// A graphics driver will load: `docs/GAMING.md` says what that opens.
    pub gpu: bool,
    /// Above the background: a demanding game can't play at low priority, or even at normal on a
    /// busy machine.
    pub normal: bool,
    /// Lets it make files in `/dev/shm`, which a core that maps its recompiled code twice has no
    /// other way of doing. Only for a core known to, as they're shared with whatever else runs
    /// under this account. `docs/GAMING.md` says what that opens.
    pub shared_memory: bool,
    /// For a core that reserves far more address space than it ever uses. It's a reservation, with
    /// nothing behind it until it's touched, so the data limit still holds what it really uses to
    /// `memory_mb`.
    pub large_address_space: bool,
}

/// The ceiling for a core that asks for a large address space. melonDS reserves 16 GiB of empty
/// address space to lay out the DS's memory, and writes through a failed reservation if it
/// doesn't get it.
pub const LARGE_ADDRESS_SPACE: u64 = 64 << 30;

/// The limit on the size of a file a core writes: it stops a core filling the disk from its save
/// folder. The largest thing it has any reason to write is a memory card or a battery save.
pub const MAX_FILE_SIZE: u64 = 1 << 30;

impl Limits {
    /// The ceiling on address space for these limits.
    pub fn address_limit(&self) -> u64 {
        let n = address_space(self.memory_mb);
        if self.large_address_space && size_of::<usize>() == 8 && n < LARGE_ADDRESS_SPACE {
            return LARGE_ADDRESS_SPACE;
        }
        n
    }
}

/// The ceiling on address space for a memory limit in MiB. It has to be far above the memory
/// itself. Address space is mostly empty reservations: a real core that held 30 MB had reserved
/// 1.9 GB, between the runtime and one C library heap per thread. The limit on what is really
/// used is the data limit.
pub fn address_space(memory_mb: i64) -> u64 {
    let n = (memory_mb as u64) << 20;
    if size_of::<usize>() < 8 {
        return n; // a 32-bit process has little to reserve from
    }
    let ceiling = n.wrapping_mul(8);
    if ceiling > 16 << 30 { ceiling } else { 16 << 30 }
}

/// The layers of the sandbox that couldn't be put on, all of them, like Go's joined errors. The
/// layers that worked stay on.
#[derive(Debug, Default)]
pub struct Error {
    errors: Vec<io::Error>,
}

impl Error {
    #[cfg(windows)]
    pub(crate) fn from_errors(errors: Vec<io::Error>) -> Self {
        Self { errors }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn new(errors: Vec<io::Error>) -> Option<Self> {
        if errors.is_empty() { None } else { Some(Self { errors }) }
    }

    /// Each layer's own error, in the order they were tried.
    pub fn errors(&self) -> &[io::Error] {
        &self.errors
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, e) in self.errors.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self { errors: vec![e] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_limit_is_far_above_memory() {
        let l = Limits { memory_mb: 4096, ..Limits::default() };
        assert_eq!(l.address_limit(), 32 << 30);
        let l = Limits { memory_mb: 256, ..Limits::default() };
        assert_eq!(l.address_limit(), 16 << 30);
        let l = Limits { memory_mb: 256, large_address_space: true, ..Limits::default() };
        assert_eq!(l.address_limit(), 64 << 30);
    }
}
