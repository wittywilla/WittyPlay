// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What each system does its own way: the sandbox around the emulator, finding its window, capturing it, and
//! sending it keys.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::io::AsyncWrite;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
use other as imp;

pub(crate) use imp::{
    BoxGuard, Window, encoders, find_window, hide_console, kill, memory_mb, new_capture, new_sink, permissions, platform_missing,
    sandbox_name, spawn_emulator, suspend, terminate, unsupported,
};

/// A capture the system refused, or couldn't make.
#[derive(Debug)]
pub(crate) enum CaptureError {
    /// Nothing will change this until the machine's owner gives permission, so the game ends with the reason
    /// rather than trying again every second.
    NoPermission(String),
    /// Anything else.
    Other(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::NoPermission(s) => write!(f, "the system refused to let this program capture the screen: {s}"),
            CaptureError::Other(s) => f.write_str(s),
        }
    }
}

/// What a system gives FFmpeg: arguments for its inputs (video first, then audio), and, for inputs that are
/// pipes, what writes into them.
#[async_trait::async_trait]
pub(crate) trait Capture: Send + Sync {
    /// FFmpeg's input arguments. Pipes are `pipe:0` (video, FFmpeg's standard input) and `pipe:3` (audio).
    fn inputs(&self) -> Vec<String>;
    /// Writes into the pipes until `cancel` or capture fails. `video` or `audio` is `None` when that input isn't
    /// a pipe.
    async fn run(&self, cancel: CancellationToken, video: Option<Box<dyn AsyncWrite + Send + Unpin>>, audio: Option<Box<dyn AsyncWrite + Send + Unpin>>) -> Result<(), String>;
    /// Lets go of the capture.
    fn close(&self);
}

/// A spawned emulator.
pub(crate) struct Spawned {
    pub pid: u32,
    /// Finishes with the exit code when the emulator has gone.
    pub wait: Pin<Box<dyn Future<Output = i32> + Send>>,
    pub boxed: Arc<BoxGuard>,
}

/// Wakes whatever waits on an emulator so it ends it at once.
pub(crate) type Killer = Arc<Notify>;
