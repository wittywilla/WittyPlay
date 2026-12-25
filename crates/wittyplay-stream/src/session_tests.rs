// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tests that run the real thing: the game runner with its built-in test core, a real FFmpeg,
//! and a viewer on the other end. They skip, and say so, where the runner or FFmpeg isn't to be had.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use wittyplay_ipc as ipc;

use crate::testkit::*;
use crate::viewer::{WS_JPEG, WS_PCM, WS_VIDEO};
use crate::wsv2::WsKind;
use crate::{Error, Options};

const LONG: Duration = Duration::from_secs(20);

fn jpeg_of(b: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let mut d = jpeg_decoder::Decoder::new(&b[1..]);
    let px = d.decode().ok()?;
    let i = d.info()?;
    Some((px, usize::from(i.width), usize::from(i.height)))
}

/// A viewer over a WebSocket gets H.264 or JPEG as it asked, with a first frame it can start on,
/// and sound as PCM at the game's rate.
async fn web_socket_fallback(mode: &str) {
    let Some(m) = manager(true) else { return };
    if mode == "h264" && !(m.config().have_encoder)("libx264") && !(m.config().have_encoder)("libopenh264") {
        skip("this FFmpeg has no H.264 encoder");
        return;
    }
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let mut c = dial(&s, mode, "pcm");
    let (mut video, mut audio, mut first_key) = (0, 0, false);
    let end = Instant::now() + LONG;
    while video < 20 || audio < 5 {
        let left = end.saturating_duration_since(Instant::now());
        let m = c.next(left).await.unwrap_or_else(|| panic!("after {video} video and {audio} audio messages: nothing"));
        if m.kind != WsKind::Binary || m.data.len() < 2 {
            continue;
        }
        let b = &m.data;
        match b[0] {
            WS_VIDEO => {
                assert_eq!(mode, "h264", "H.264 when JPEG was asked for");
                if video == 0 {
                    first_key = b[1] & 1 == 1;
                    assert!(b[10..].starts_with(&[0, 0, 0, 1]), "expected Annex B");
                }
                video += 1;
            }
            WS_JPEG => {
                assert_eq!(mode, "jpeg", "JPEG when H.264 was asked for");
                let (_, w, _) = jpeg_of(b).expect("a JPEG");
                assert_eq!(w, 256, "JPEG width");
                first_key = true;
                video += 1;
            }
            WS_PCM => {
                assert_eq!(u32::from_le_bytes(b[1..5].try_into().unwrap()), 44100, "wrong sample rate");
                audio += 1;
            }
            _ => {}
        }
    }
    assert!(first_key, "a viewer's first frame must be one its decoder can start on");
    s.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn web_socket_fallbacks_h264() {
    web_socket_fallback("h264").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn web_socket_fallbacks_jpeg() {
    web_socket_fallback("jpeg").await;
}

async fn next_jpeg(c: &mut Client) -> Vec<u8> {
    let end = Instant::now() + LONG;
    loop {
        let m = c.next(end.saturating_duration_since(Instant::now())).await.expect("a picture");
        if m.kind == WsKind::Binary && m.data.first() == Some(&WS_JPEG) {
            return m.data;
        }
    }
}

/// A viewer who connects while a menu has paused the game still gets a picture, and the game stays
/// paused.
#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_joining_while_paused_still_gets_a_picture() {
    let Some(m) = manager(false) else { return };
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let mut first = dial(&s, "jpeg", "pcm");
    next_jpeg(&mut first).await;
    s.pause(true).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut second = dial(&s, "jpeg", "pcm");
    next_jpeg(&mut second).await;
    drop(first);
    assert!(s.view().paused, "a new viewer must not unpause a game a menu has paused");
    s.stop().await;
}

/// A paused game's picture is sent again now and then, for a viewer arriving and a player watching
/// for a stuck stream, but not at the rate of a running game: a menu can be open for an hour, and
/// each repeat is a frame encoded again.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_game_repeats_its_picture_slowly() {
    let Some(m) = manager(false) else { return };
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let mut c = dial(&s, "jpeg", "pcm");
    next_jpeg(&mut c).await;
    s.pause(true).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await; // the last of the running game's frames
    let before = s.ctl.frames_fed.load(Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let fed = s.ctl.frames_fed.load(Ordering::Relaxed) - before;
    eprintln!("the picture was sent {fed} times in 2 s while paused");
    assert!(fed > 0, "a paused game sent its picture no more");
    // Four a second, and a little room for a slow machine. It was 40.
    assert!(fed <= 12, "a paused game sent its picture {fed} times in 2 s");
    s.stop().await;
}

/// Repeats of the same state heal lost packets, but don't count as someone playing: otherwise an
/// abandoned tab would keep a game running forever.
#[tokio::test(flavor = "multi_thread")]
async fn repeated_input_is_not_activity() {
    let Some(m) = manager(false) else { return };
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let long = Instant::now().checked_sub(Duration::from_secs(3600)).unwrap_or_else(Instant::now);
    s.view().last_input = long;
    s.input(&input(0, 0)); // the state it already has
    assert_eq!(s.view().last_input, long, "a repeat should not count as activity");
    s.input(&input(0, 1 << 3));
    assert_ne!(s.view().last_input, long, "a change should count as activity");
    s.stop().await;
}

/// Input that isn't input is dropped, an oversized offer is refused, and there are no slots past
/// the last.
#[tokio::test(flavor = "multi_thread")]
async fn bad_input_is_ignored() {
    let Some(m) = manager(false) else { return };
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    s.input(&[]);
    s.input(&[0u8; 5]);
    s.input(&input(200, 0xffff)); // no such player
    let hello = crate::Hello { v: crate::hello::STREAM_VERSION, ..crate::Hello::default() };
    let big = "x".repeat(crate::connect::MAX_OFFER_SIZE + 1);
    assert!(s.connect(hello, &big, false).await.is_err(), "an oversized offer should be refused");
    assert!(crate::control::slot_name(crate::control::SLOT_PREV_AUTO_LAST + 1).is_err(), "a slot past the last should not exist");
    assert!(crate::control::slot_name(-1).is_err(), "slot -1 should not exist");
    s.stop().await;
}

fn opts(rom: &std::path::Path, user: i64, item: i64, gpu: bool) -> Options {
    Options {
        user_id: user,
        item_id: item,
        title: "Test".into(),
        core: ipc::TEST_CORE.into(),
        rom: rom.to_string_lossy().into_owned(),
        system_dir: rom.parent().unwrap().to_string_lossy().into_owned(),
        save_dir: tempfile::tempdir().unwrap().keep().to_string_lossy().into_owned(),
        gpu,
        ..Options::default()
    }
}

fn rom_file() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let rom = d.path().join("g.wittytest");
    std::fs::write(&rom, b"x").unwrap();
    (d, rom)
}

/// Only so many games at once; the same account starting another replaces its first.
#[tokio::test(flavor = "multi_thread")]
async fn the_session_limit_holds_and_an_account_replaces_its_own_game() {
    let Some(m) = manager(false) else { return };
    m.configure(|c| c.max_sessions = 1);
    let (a, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let (_d, rom) = rom_file();
    assert!(matches!(m.start(opts(&rom, 2, 8, false)).await, Err(Error::Busy)), "want Busy");
    let b = m.start(opts(&rom, 1, 9, false)).await.expect("the same account starts another");
    assert!(m.get(a.id()).is_none(), "the first session should have ended");
    b.stop().await;
}

/// A game that can't be read fails, and nothing is left running.
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_game_fails_cleanly() {
    let Some(m) = manager(false) else { return };
    let d = tempfile::tempdir().unwrap();
    assert!(m.start(opts(&d.path().join("missing"), 1, 1, false)).await.is_err(), "a missing game should fail");
    assert_eq!(m.count(), 0, "no session should remain");
}

/// A touch goes from a client to the core: the test core draws a white cross where the pointer is
/// pressed, and a JPEG viewer sees it.
#[tokio::test(flavor = "multi_thread")]
async fn a_pointer_reaches_the_core_and_shows() {
    let Some(m) = manager(false) else { return };
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let mut c = dial(&s, "jpeg", "pcm");
    // Three quarters across and a quarter down.
    let mut press = vec![ipc::POINTER_MARK, 1, 0, 0, 0, 0];
    press[2..4].copy_from_slice(&16383i16.to_le_bytes());
    press[4..6].copy_from_slice(&(-16383i16).to_le_bytes());
    c.binary(&press).await;
    async fn white(c: &mut Client, x: usize, y: usize) -> bool {
        loop {
            let b = next_jpeg(c).await;
            let Some((px, w, _)) = jpeg_of(&b) else { continue };
            let at = (y * w + x) * 3;
            return px[at] > 200 && px[at + 1] > 200 && px[at + 2] > 200;
        }
    }
    let mut found = false;
    for _ in 0..300 {
        if white(&mut c, 192, 56).await {
            found = true;
            break;
        }
    }
    assert!(found, "the touch never showed up at the place it was made");
    press[1] = 0;
    c.binary(&press).await;
    let mut gone = false;
    for _ in 0..300 {
        if !white(&mut c, 192, 56).await {
            gone = true;
            break;
        }
    }
    assert!(gone, "the touch never ended");
    s.stop().await;
}

/// Games on the graphics card are limited, software ones aren't, and a game on the card prefers
/// hardware encoders.
#[tokio::test(flavor = "multi_thread")]
async fn the_gpu_limit_holds_and_gpu_games_prefer_hardware_encoders() {
    let Some(m) = manager(false) else { return };
    m.configure(|c| {
        c.max_gpu = 1;
        c.max_sessions = 4;
        c.have_encoder = std::sync::Arc::new(|_| true);
        c.hw_encoders = vec!["h264_qsv".into()];
        c.gpu_encoders = vec!["h264_nvenc".into(), "h264_qsv".into()];
    });
    let (_d, rom) = rom_file();
    let a = m.start(opts(&rom, 1, 7, true)).await.expect("the first game on the card");
    assert!(matches!(m.start(opts(&rom, 2, 7, true)).await, Err(Error::GpuBusy)), "a second game on the card should be refused");
    let b = m.start(opts(&rom, 3, 7, false)).await.expect("a software-rendered game doesn't use the card");
    let got = a.chain("h264");
    assert_eq!((got[0].as_str(), got[1].as_str()), ("h264_nvenc", "h264_qsv"), "GPU game's encoders: {got:?}");
    assert_eq!(b.chain("h264")[0], "h264_qsv", "software game's encoders");
    a.stop().await;
    b.stop().await;
}

/// A game can change resolution twice in a moment, so an encoder can be stopped before it has made
/// a frame. That says nothing against the encoder.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_an_encoder_early_is_no_failure() {
    let Some(m) = manager(true) else { return };
    if !(m.config().have_encoder)("libx264") {
        skip("this FFmpeg has no libx264");
        return;
    }
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let hdr = ipc::VideoHeader { width: 64, height: 64, format: 1 };
    let e = {
        let st = s.view();
        s.start_video_encoder_for_test(&st, "h264", "libx264", hdr, 60.0).expect("starts")
    };
    e.stop();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!m.inner.bad_enc.lock().unwrap().contains("libx264"), "the encoder was blamed for being stopped");
    s.stop().await;
}

/// A keyframe asked for, or a new bitrate, means another encoder. The one in use carries on until
/// the new one's first frame, so the picture doesn't stop while FFmpeg starts.
#[tokio::test(flavor = "multi_thread")]
async fn another_encoder_takes_over_without_a_gap() {
    let Some(m) = manager(true) else { return };
    if !(m.config().have_encoder)("libx264") && !(m.config().have_encoder)("libopenh264") {
        skip("this FFmpeg has no H.264 encoder");
        return;
    }
    let (s, _dir) = start_game(&m, tempfile::tempdir().unwrap().keep(), false).await;
    let mut c = dial(&s, "h264", "pcm");
    let (ftx, mut frx) = tokio::sync::mpsc::unbounded_channel::<Instant>();
    let first = loop {
        let m = c.next(Duration::from_secs(60)).await.expect("a picture");
        if m.kind == WsKind::Binary && m.data.first() == Some(&WS_VIDEO) {
            break Instant::now();
        }
    };
    let _ = first;
    tokio::spawn(async move {
        while let Some(m) = c.next(Duration::from_secs(60)).await {
            if m.kind == WsKind::Binary && m.data.first() == Some(&WS_VIDEO) {
                let _ = ftx.send(Instant::now());
            }
        }
    });
    tokio::time::sleep(crate::feedback::KEY_MIN_GAP + Duration::from_millis(100)).await; // past its own first keyframe
    let (old, starts, asked, next) = {
        let mut v = s.view();
        let (old, starts) = (v.h264.clone(), v.video_starts);
        let asked = Instant::now();
        s.replace_encoder_locked(&mut v, "h264", asked, false);
        (old, starts, asked, v.h264_next.clone())
    };
    let (old, _next) = (old.expect("an encoder in use"), next.expect("no second encoder was started"));
    while frx.try_recv().is_ok() {}
    // Until it takes over, the old one's frames still arrive.
    let (mut during, took);
    during = 0;
    loop {
        let at =
            tokio::time::timeout(Duration::from_secs(60), frx.recv()).await.expect("the second encoder never took over").expect("frames");
        let now = s.view().h264.clone();
        if now.is_some_and(|n| std::sync::Arc::ptr_eq(&n, &old)) {
            during += 1;
        } else {
            took = at;
            break;
        }
    }
    eprintln!("took over {:?} after being asked, with {during} frames from the first meanwhile", took.duration_since(asked));
    // At 60 frames a second, a hand-over this long should let several through. One that held up the
    // loop while the second started let one through in 181 ms.
    assert!(
        !(took.duration_since(asked) > Duration::from_millis(150) && during < 2),
        "the picture stopped while the second encoder started"
    );
    assert!(old.asked.load(Ordering::Acquire), "the first encoder wasn't stopped once the second took over");
    let (now_starts, next_left) = {
        let v = s.view();
        (v.video_starts, v.h264_next.is_some())
    };
    assert!(now_starts == starts + 1 && !next_left, "encoders started: {} more; one still starting: {next_left}", now_starts - starts);
    s.stop().await;
}
