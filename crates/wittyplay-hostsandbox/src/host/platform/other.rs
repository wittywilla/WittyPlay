// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Linux and FreeBSD run an emulator in `wittyplay-local` instead: a virtual X display of its own, boxed in by
//! bubblewrap on Linux. Nothing here is used on them.

use std::time::Duration;

use wittyplay_docker::Error;
use wittyplay_inputagent::Sink;

use super::{Capture, CaptureError, Spawned};
use crate::host::plan::Plan;
use crate::host::runtime::Permission;

fn here() -> Error {
    Error::Message(format!("emulators on this machine run in WittyPlay's local sandbox on {}", std::env::consts::OS))
}

pub(crate) fn unsupported() -> String {
    format!(
        "on {} an emulator on this machine runs in the local sandbox, with a display of its own, not on the desktop",
        std::env::consts::OS
    )
}

pub(crate) fn platform_missing() -> Vec<String> {
    Vec::new()
}

pub(crate) fn permissions() -> Vec<Permission> {
    Vec::new()
}

pub(crate) fn sandbox_name() -> &'static str {
    "none"
}

pub(crate) fn memory_mb() -> i64 {
    0
}

pub(crate) fn encoders() -> Vec<&'static str> {
    vec!["x264"]
}

/// An emulator's window.
#[derive(Clone, Debug)]
pub(crate) struct Window;

/// The system's own sandbox around an emulator.
pub(crate) struct BoxGuard;

impl BoxGuard {
    pub(crate) fn close(&self) {}
}

pub(crate) fn hide_console(_: &mut tokio::process::Command) {}

pub(crate) fn spawn_emulator(_: &Plan, _: std::fs::File) -> Result<Spawned, Error> {
    Err(here())
}

pub(crate) async fn find_window(_: u32, _: &BoxGuard, _: Duration) -> Result<Window, String> {
    Err(here().to_string())
}

pub(crate) fn new_sink(_: u32, _: &Window, _: i64, _: i64) -> Option<Box<dyn Sink>> {
    None
}

pub(crate) fn new_capture(_: &Window, _: i64, _: i64, _: i64) -> Result<Box<dyn Capture>, CaptureError> {
    Err(CaptureError::Other(here().to_string()))
}

pub(crate) fn suspend(_: u32, _: &BoxGuard, _: bool) -> Result<(), Error> {
    Err(here())
}

pub(crate) fn kill(_: u32, _: &BoxGuard) {}

pub(crate) fn terminate(_: u32, _: &BoxGuard) {}
