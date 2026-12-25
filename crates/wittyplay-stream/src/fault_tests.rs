// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a session does when its runner misbehaves, with a fake runner program that crashes, dies,
//! never finishes loading, says it is ready too often or leaves a child holding its pipes
//! (`src/bin/fake_runner.rs`). They never need FFmpeg or the real runner.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::config::CoreChoice;
use crate::session::{Manager, STUCK_LIMIT, Session, describe_exit};
use crate::testkit::*;
use crate::{Config, Error, Options};

async fn stops_within(s: &Arc<Session>, d: Duration) -> bool {
    tokio::time::timeout(d, s.stop()).await.is_ok()
}

fn counter() -> (Arc<AtomicUsize>, Arc<dyn Fn() + Send + Sync>) {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    (
        n,
        Arc::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        }),
    )
}

#[tokio::test]
async fn a_crash_while_loading_says_so_plainly() {
    let m = fake_manager("crash-loading");
    let err = m.start(fake_options("fake")).await.err().expect("a crash while loading must fail the start");
    let text = err.to_string();
    assert!(text.contains("emulator crashed") && !text.contains("0xc0000005"), "message: {text:?}");
    assert_eq!(m.count(), 0, "no session should remain");
}

#[tokio::test]
async fn a_crash_while_playing_tells_the_viewer() {
    let m = fake_manager("crash-playing");
    let s = m.start(fake_options("fake")).await.expect("it starts");
    let mut c = dial(&s, "jpeg", "pcm");
    let e = c.event("ended").await;
    let text = e["text"].as_str().unwrap_or_default();
    assert!(text.contains("emulator crashed"), "message: {text:?}");
}

#[tokio::test]
async fn a_game_that_wont_load_tries_the_next_core() {
    let m = fake_manager("crash-on-bad");
    let (cleaned, cleanup) = counter();
    let s = m
        .start(Options {
            fallbacks: vec![
                CoreChoice { core: "bad".into(), ..CoreChoice::default() },
                CoreChoice { core: "good".into(), ..CoreChoice::default() },
            ],
            cleanup: Some(cleanup),
            ..fake_options("bad")
        })
        .await
        .expect("the next core plays");
    assert!(s.info().core.starts_with("crash-on-bad"), "playing on {:?}", s.info().core);
    assert_eq!(cleaned.load(Ordering::SeqCst), 0, "the unpacked game was removed while it was still needed");
    s.stop().await;
    assert_eq!(cleaned.load(Ordering::SeqCst), 1, "the unpacked game should go when the game ends");
}

#[tokio::test]
async fn every_core_failing_says_so_and_cleans_up() {
    let m = fake_manager("crash-loading");
    let (cleaned, cleanup) = counter();
    let err = m
        .start(Options {
            fallbacks: vec![
                CoreChoice { core: "b".into(), ..CoreChoice::default() },
                CoreChoice { core: "c".into(), ..CoreChoice::default() },
            ],
            cleanup: Some(cleanup),
            ..fake_options("a")
        })
        .await
        .err()
        .expect("it fails");
    assert!(err.to_string().contains("emulator crashed"), "error: {err}");
    assert!(cleaned.load(Ordering::SeqCst) > 0, "nothing cleaned up");
}

#[test]
fn describe_exit_cases() {
    for (input, want) in [
        ("Exception 0xc0000005 0x0", "crashed"),
        ("signal arrived during external code", "crashed"),
        ("Exception 0xc000001d illegal", "this processor"),
        ("fatal error: runtime: out of memory", "out of memory"),
        ("mmap: cannot allocate memory", "out of memory"),
        ("", "crashed"),
    ] {
        let got = describe_exit(input);
        assert!(got.contains(want), "{input:?}: {got:?}");
    }
}

#[tokio::test]
async fn a_refused_core_steps_aside_for_a_fallback_and_says_why_alone() {
    let m = fake_manager("crash-on-bad");
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game.bin");
    std::fs::write(&rom, b"ps2 disc data").unwrap();
    let rom = rom.to_string_lossy().into_owned();

    // With a second core available, the first is skipped without crashing and the second runs.
    let (cleaned, cleanup) = counter();
    let s = m
        .start(Options {
            title: "PS2 Bin".into(),
            console: "ps2".into(),
            core_id: "play".into(),
            rom: rom.clone(),
            fallbacks: vec![CoreChoice { core: "good".into(), core_id: "pcsx2".into(), ..CoreChoice::default() }],
            cleanup: Some(cleanup),
            ..fake_options("bad")
        })
        .await
        .expect("the fallback plays");
    assert_eq!(s.core_id(), "pcsx2");
    assert_eq!(cleaned.load(Ordering::SeqCst), 0, "unpacked game cleaned up before session ended");
    s.stop().await;
    assert_eq!(cleaned.load(Ordering::SeqCst), 1, "unpacked game not cleaned up on stop");

    // Alone, it refuses cleanly without starting the runner process.
    let alone = Manager::new(Config {
        rooms: Some(crate::direct::DirectRooms::new("a-runner-that-must-never-start")),
        ffmpeg: "unused".into(),
        ..Config::default()
    });
    let (cleaned, cleanup) = counter();
    let err = alone
        .start(Options {
            console: "ps2".into(),
            core_id: "play".into(),
            core: "play_libretro.so".into(),
            rom,
            cleanup: Some(cleanup),
            ..fake_options("play_libretro.so")
        })
        .await
        .err()
        .expect("a refusal");
    let text = err.to_string();
    assert!(text.contains("Play!") && text.contains("LRPS2"), "expected the refusal, got {text}");
    assert_eq!(cleaned.load(Ordering::SeqCst), 1, "expected cleanup when no fallback core remains");
}

#[tokio::test]
async fn saying_ready_twice_cant_hold_up_stopping() {
    let m = fake_manager("repeats-ready");
    let s = m.start(fake_options("fake")).await.expect("it starts");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(stops_within(&s, Duration::from_secs(10)).await, "stop hung, holding {} sessions", m.count());
    m.stop_all().await;
}

/// A child keeps the runner's pipes open after the runner is gone.
#[cfg(unix)]
#[tokio::test]
async fn a_child_cant_hold_up_stopping() {
    let m = fake_manager("forks");
    crate::session::PIPES_GRACE_MS.store(1000, Ordering::Relaxed);
    let s = m.start(fake_options("fake")).await.expect("it starts");
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The child holds on for 30 seconds; the session lets go of the pipes after the grace.
    let began = Instant::now();
    assert!(stops_within(&s, Duration::from_secs(20)).await, "stop hung, holding {} sessions", m.count());
    assert!(began.elapsed() < Duration::from_secs(20));
    m.stop_all().await;
    crate::session::PIPES_GRACE_MS.store(5000, Ordering::Relaxed);
}

/// A runner that has stopped reading its commands, with the pipe to it full: a command is blocked
/// on that pipe, holding it, until the runner is ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_runner_not_reading_cant_hold_up_stopping() {
    let m = fake_manager("plain");
    let s = m.start(fake_options("fake")).await.expect("it starts");
    let holder = {
        let s = s.clone();
        std::thread::spawn(move || {
            let held = s.stdin.lock().unwrap();
            while !s.is_done() {
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(held);
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    s.stopping.store(true, Ordering::Release);
    let s2 = s.clone();
    let stopped = tokio::spawn(async move { s2.stop().await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.kill(); // what stop's own limit does, sooner
    let done = tokio::time::timeout(Duration::from_secs(10), stopped).await;
    assert!(done.is_ok(), "stop hung behind the command");
    let _ = holder.join();
    m.stop_all().await;
}

#[tokio::test]
async fn leaving_while_loading_doesnt_start_the_next_core() {
    let m = fake_manager("plain");
    let (cleaned, cleanup) = counter();
    let a = Options {
        fallbacks: vec![CoreChoice { core: "fast".into(), ..CoreChoice::default() }],
        cleanup: Some(cleanup),
        ..fake_options("slow")
    };
    let m2 = m.clone();
    let first = tokio::spawn(async move { m2.start(a).await.map(|_| ()) });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let b = Options { item_id: 8, ..fake_options("fast") };
    m.start(b).await.expect("the second game starts");
    let r = first.await.unwrap();
    assert!(matches!(r, Err(Error::Replaced)), "the game left behind: {r:?}");
    assert_eq!(m.count(), 1, "games for one account");
    let end = Instant::now() + Duration::from_secs(5);
    while cleaned.load(Ordering::SeqCst) == 0 && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(cleaned.load(Ordering::SeqCst) > 0, "what the game held back wasn't let go");
    m.stop_all().await;
}

#[tokio::test]
async fn a_next_core_brings_its_own_settings() {
    let m = fake_manager("plain");
    let s = m
        .start(Options {
            core_id: "first".into(),
            runner_args: vec!["-first-core".into()],
            fallbacks: vec![CoreChoice {
                core: "fast".into(),
                core_id: "second".into(),
                runner_args: vec!["-second-core".into()],
                ..CoreChoice::default()
            }],
            ..fake_options("dies")
        })
        .await
        .expect("the next core plays");
    assert_eq!(s.core_id(), "second");
    let got = s.info().core;
    assert!(got.contains("-second-core") && !got.contains("-first-core"), "the runner was given {got:?}");
    m.stop_all().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_starts_at_once_end_cleanly() {
    let m = fake_manager("plain");
    let mut all = Vec::new();
    for _ in 0..40 {
        let m = m.clone();
        all.push(tokio::spawn(async move {
            let _ = m.start(fake_options("fast")).await;
        }));
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let done = tokio::time::timeout(Duration::from_secs(90), async {
        for h in all {
            let _ = h.await;
        }
    })
    .await;
    assert!(done.is_ok(), "some are still waiting");
    m.stop_all().await;
}

/// A session stopped when no runner could be started has nothing to wait for.
#[tokio::test]
async fn stopping_with_no_runner() {
    let m = Manager::new(Config {
        rooms: Some(crate::direct::DirectRooms::new(
            std::env::temp_dir().join("no-such-program-for-a-runner").to_string_lossy().into_owned(),
        )),
        ffmpeg: "nope".into(),
        ..Config::default()
    });
    let s = Session::new(m.inner.clone(), "x".into(), fake_options("fake"), m.config());
    assert!(s.start().await.is_err(), "it started");
    assert!(stops_within(&s, Duration::from_secs(5)).await, "stop hung");
}

#[tokio::test]
async fn a_resume_that_fails_keeps_the_save() {
    let m = fake_manager("saves-on-quit");
    let o = Options { resume: true, ..fake_options("fake") };
    let save = std::path::PathBuf::from(&o.save_dir);
    std::fs::write(save.join("auto.state"), b"hours of progress").unwrap();
    let s = m.start(o).await.expect("it starts");
    let end = Instant::now() + Duration::from_secs(5);
    while s.resumed.load(Ordering::Relaxed) && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!s.info().resumed, "it says it resumed");
    s.stop().await;
    let prev = std::fs::read(save.join("autoprev.state")).expect("the save the core couldn't load is kept");
    assert_eq!(prev, b"hours of progress");
    assert_eq!(std::fs::read(save.join("auto.state")).unwrap(), b"a fresh machine");
}

#[tokio::test]
async fn loading_isnt_being_left_alone() {
    let m = Manager::new(Config::default());
    let s = Session::new(m.inner.clone(), "x".into(), fake_options("fake"), m.config());
    let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(3600)) else {
        skip("this machine started less than an hour ago");
        return;
    };
    s.view().no_viewer_since = long_ago;
    assert!(!s.idle_too_long(), "a game still loading was stopped for having nobody watching");
    s.loaded.store(true, Ordering::Release);
    assert!(s.idle_too_long(), "a loaded game nobody is watching should stop");
}

/// Nobody has anything to watch until it's loaded, however long that took.
#[tokio::test]
async fn the_wait_for_a_viewer_starts_when_its_loaded() {
    let m = fake_manager("plain");
    let s = m.start(fake_options("fake")).await.expect("it starts");
    let since = s.view().no_viewer_since.elapsed();
    assert!(
        s.loaded.load(Ordering::Acquire) && since < Duration::from_secs(5),
        "loaded {}, waiting {since:?}",
        s.loaded.load(Ordering::Acquire)
    );
    m.stop_all().await;
}

#[tokio::test]
async fn holding_rewind_isnt_being_stuck() {
    let m = Manager::new(Config::default());
    let s = Session::new(m.inner.clone(), "x".into(), fake_options("fake"), m.config());
    s.view().paused = false;
    s.last_frame.store(crate::unix_nanos() - 2 * STUCK_LIMIT.as_nanos() as i64, Ordering::Relaxed);
    assert!(s.stuck(), "no frames for this long is stuck");
    s.ctl.rewinding.store(true, Ordering::Relaxed);
    assert!(!s.stuck(), "held at the start of the rewind buffer, the game would be killed without saving");
}

#[tokio::test]
async fn an_encoder_that_dies_is_replaced_and_then_avoided() {
    let m = Manager::new(Config { rooms: Some(crate::direct::DirectRooms::new("nope")), ffmpeg: "nope".into(), ..Config::default() });
    let s = Session::new(m.inner.clone(), "x".into(), fake_options("fake"), m.config());
    for i in 1..=crate::encoder::ENCODER_LIVES {
        let e = crate::encoder::VideoEncoder::bare("libx264", "h264");
        s.view().h264 = Some(e.clone());
        s.encoder_lost(&e);
        assert!(s.view().h264.is_none(), "the dead one is still in use, so the picture would stay frozen");
        let bad = m.inner.bad_enc.lock().unwrap().contains("libx264");
        assert_eq!(bad, i == crate::encoder::ENCODER_LIVES, "after {i}: marked bad {bad}");
    }
}

/// A game left while it is still loading (another device started one) keeps the battery save: what there is to
/// restore is sent before anything can tell the runner to quit.
#[tokio::test]
async fn leaving_while_loading_restores_before_quitting() {
    let m = fake_manager("echoes-ram");
    let o = fake_options("fake");
    let save = std::path::PathBuf::from(&o.save_dir);
    std::fs::write(save.join("save.srm"), b"my castle").unwrap();
    let m2 = m.clone();
    let first = tokio::spawn(async move { m2.start(o).await.map(|_| ()) });
    while m.for_user(1).is_none() {
        tokio::task::yield_now().await;
    }
    m.for_user(1).unwrap().stop().await;
    let _ = first.await;
    assert_eq!(std::fs::read(save.join("save.srm")).unwrap(), b"my castle");
}

/// Two devices starting at the same moment get one game, not two writing the same folder.
#[tokio::test(flavor = "multi_thread")]
async fn two_starts_at_once_leave_one_game() {
    let m = fake_manager("plain");
    for _ in 0..5 {
        let (a, b) = (m.clone(), m.clone());
        let a = tokio::spawn(async move { a.start(fake_options("fake")).await.map(|_| ()) });
        let b = tokio::spawn(async move { b.start(fake_options("fake")).await.map(|_| ()) });
        let _ = (a.await, b.await);
        assert_eq!(m.count(), 1, "games for one account");
    }
    m.stop_all().await;
}
