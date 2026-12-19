// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A process group of the sandbox's own, so one signal reaches everything in it and nothing else.

use tokio::process::Command;

/// The signals the sandbox sends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Sig {
    Term,
    Kill,
    Stop,
    Cont,
}

/// Gives the sandbox a process group of its own.
#[cfg(unix)]
pub(crate) fn own_group(cmd: &mut Command) {
    cmd.process_group(0);
}

#[cfg(unix)]
pub(crate) fn signal_group(pid: u32, sig: Sig) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let s = match sig {
        Sig::Term => Signal::TERM,
        Sig::Kill => Signal::KILL,
        Sig::Stop => Signal::STOP,
        Sig::Cont => Signal::CONT,
    };
    if let Some(p) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(p, s);
    }
}

/// Windows has no local sandbox (`missing` says why); these only let the crate build there.
#[cfg(not(unix))]
pub(crate) fn own_group(_: &mut Command) {}

#[cfg(not(unix))]
pub(crate) fn signal_group(_: u32, _: Sig) {}
