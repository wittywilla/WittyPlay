// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The sound of an emulator shown through its own desktop, which carries none: FFmpeg takes it from the container's
//! silent output and sends it to WittyPlay, only while WittyPlay asks for it.

use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use wittyplay_ipc::{RTP_OPUS, RTP_PCM, SOUND_RATE, SoundAs};

/// How long to wait before an encoder that stopped by itself is started again.
const AGAIN: Duration = Duration::from_secs(1);

/// Starts and stops the sound's encoder. Dropping it stops the encoder.
pub struct SoundEncoder {
    program: String,
    /// The host and port the RTP goes to.
    to: String,
    running: Option<(SoundAs, CancellationToken)>,
}

impl SoundEncoder {
    /// An encoder that sends to `host`'s `port`. Nothing runs until [`SoundEncoder::set`].
    pub fn new(host: &str, port: u16) -> Self {
        SoundEncoder { program: "ffmpeg".into(), to: format!("{host}:{port}"), running: None }
    }

    /// Runs this instead of the FFmpeg on the path.
    pub fn with_program(mut self, program: impl Into<String>) -> Self {
        self.program = program.into();
        self
    }

    /// Has the sound sent this way from now on. Asking for what is already so changes nothing. Called on a tokio runtime.
    pub fn set(&mut self, want: SoundAs) {
        if self.running.as_ref().map_or(SoundAs::Off, |(how, _)| *how) == want {
            return;
        }
        self.stop();
        if want == SoundAs::Off {
            return;
        }
        let stop = CancellationToken::new();
        tokio::spawn(run(self.program.clone(), arguments(want, &self.to), stop.clone()));
        self.running = Some((want, stop));
    }

    fn stop(&mut self) {
        if let Some((_, stop)) = self.running.take() {
            stop.cancel();
        }
    }
}

impl Drop for SoundEncoder {
    fn drop(&mut self) {
        self.stop();
    }
}

/// FFmpeg's arguments, as the entrypoint's for a streamed emulator: small pieces from the output's monitor, no
/// buffering, and 10 milliseconds of Opus a packet.
fn arguments(want: SoundAs, to: &str) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "warning", "-nostdin", "-fflags", "nobuffer", "-flags", "low_delay"]
        .into_iter()
        .chain(["-f", "pulse", "-fragment_size", "960", "-ar"])
        .map(str::to_string)
        .collect();
    a.extend([SOUND_RATE.to_string(), "-ac".into(), "2".into(), "-i".into(), "wittyplay.monitor".into()]);
    let kind = if want == SoundAs::Pcm {
        a.extend(["-c:a", "pcm_s16be"].map(String::from));
        RTP_PCM
    } else {
        a.extend(["-c:a", "libopus", "-b:a", "128k", "-application", "lowdelay", "-frame_duration", "10"].map(String::from));
        RTP_OPUS
    };
    a.extend(["-f".into(), "rtp".into(), "-payload_type".into(), kind.to_string(), format!("rtp://{to}?pkt_size=1200")]);
    a
}

async fn run(program: String, args: Vec<String>, stop: CancellationToken) {
    while !stop.is_cancelled() {
        // FFmpeg writes the session's description to its output, which nobody reads.
        let started = Command::new(&program).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).kill_on_drop(true).spawn();
        match started {
            Ok(mut child) => tokio::select! {
                _ = child.wait() => {}
                () = stop.cancelled() => {
                    let _ = child.kill().await;
                    return;
                }
            },
            Err(e) => eprintln!("wittyplay-input-agent: the sound's encoder couldn't start: {e}"),
        }
        tokio::select! {
            () = stop.cancelled() => {}
            () = tokio::time::sleep(AGAIN) => {}
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// In place of FFmpeg: it writes its process's number and what it was asked, and goes on until it is stopped.
    fn stand_in(dir: &Path, then: &str) -> String {
        let at = dir.join("encoder");
        std::fs::write(&at, format!("#!/bin/sh\necho \"$$ $*\" >>'{}'\n{then}\n", dir.join("log").display())).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
        at.to_string_lossy().into_owned()
    }

    async fn starts(dir: &Path, n: usize) -> Vec<String> {
        for _ in 0..1000 {
            let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
            if log.lines().count() >= n && log.ends_with('\n') {
                return log.lines().map(str::to_string).collect();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the encoder wasn't started {n} times");
    }

    async fn gone(line: &str) {
        let pid = rustix::process::Pid::from_raw(line.split(' ').next().unwrap().parse().unwrap()).unwrap();
        for _ in 0..1000 {
            if rustix::process::test_kill_process(pid).is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the encoder is still running");
    }

    /// One encoder runs while sound is wanted, another in its place when it is wanted another way, and none after.
    #[tokio::test]
    async fn the_encoder_runs_only_while_its_wanted() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = SoundEncoder::new("172.30.0.1", 4002).with_program(stand_in(dir.path(), "exec sleep 600"));
        e.set(SoundAs::Off);
        e.set(SoundAs::Opus);
        e.set(SoundAs::Opus);
        let first = starts(dir.path(), 1).await;
        assert!(first[0].contains("-i wittyplay.monitor -c:a libopus"), "{first:?}");
        assert!(first[0].ends_with("-payload_type 111 rtp://172.30.0.1:4002?pkt_size=1200"), "{first:?}");
        e.set(SoundAs::Pcm);
        let both = starts(dir.path(), 2).await;
        assert!(both[1].contains("-c:a pcm_s16be -f rtp -payload_type 112"), "{both:?}");
        gone(&both[0]).await;
        drop(e);
        gone(&both[1]).await;
        assert_eq!(starts(dir.path(), 2).await.len(), 2, "asking twice started one");
    }

    /// An encoder that ends by itself is started again.
    #[tokio::test]
    async fn an_encoder_that_ended_is_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = SoundEncoder::new("172.30.0.1", 4002).with_program(stand_in(dir.path(), "exit 1"));
        e.set(SoundAs::Opus);
        starts(dir.path(), 2).await;
    }
}
