// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Runs a standalone emulator without Docker: in a bubblewrap sandbox on this machine, held to memory,
//! processor and process limits by a systemd scope. It's for a Linux server that has no Docker daemon, or whose
//! owner doesn't want anything to hold the daemon's socket. It takes the same hardened
//! [`Spec`](wittyplay_docker::Spec) the Docker engine takes ([`wittyplay_docker::build`] with `local` set) and is a
//! [`wittyplay_docker::Runtime`], so the lifecycle, the limits and the session code are shared.
//!
//! What the sandbox is: new user, mount, PID, IPC, UTS, cgroup and network namespaces (`--unshare-all`), so the
//! emulator sees no other process, has no capabilities, and has no network at all, only a loopback of its own; a
//! root made of the system's `/usr` and a few folders of `/etc` read-only, with the game, BIOS folder and
//! emulator read-only and one person's saves writable; and it dies with the module (`--die-with-parent`). The
//! picture, sound and input cross through one Unix socket (`wittyplay_inputagent::bridge`).
//!
//! What it isn't: there's no seccomp filter (bubblewrap applies one only if handed a compiled program, and none
//! is written yet), and the emulator runs on this machine's own kernel and libraries rather than an image's. A
//! container is the stronger box.
//!
//! Only Linux has it, and FreeBSD without a sandbox (limits only). bubblewrap is Linux's; the emulators in the
//! list are Linux programs; and macOS's sandbox-exec and Windows's job objects have no X display or PulseAudio to
//! capture from (`wittyplay-hostsandbox` runs emulators on those systems' own desktops).

mod limits;
mod local;
mod proc;

pub use limits::args_limits_only;
pub use local::{ENTRYPOINT, Local, TOOL_DIR, args};

#[cfg(test)]
mod tests;
