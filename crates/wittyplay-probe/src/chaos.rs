// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `chaos`: ends each process in turn while a game is being played, and sees what becomes of it. A
//! fault passes if a moving picture comes back without anyone doing anything, and nothing that was
//! saved has gone.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;
use wittyplay_stream::session::ProcessIds;

use crate::flags::{Spec, parse};
use crate::game::{GAME_FLAGS, input_message};
use crate::procs::{alive, kill};
use crate::rig::{RIG_FLAGS, Rig, RigFlags};

const CHAOS_FLAGS: &[Spec] =
    &[Spec::on("server-child", "false", "be the server the last test ends: it prints what it started and plays until killed")];

/// A duration as a person reads it: `340ms`, or `1.2s`.
pub fn show_duration(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        return format!("{ms}ms");
    }
    let s = format!("{:.3}", d.as_secs_f64());
    format!("{}s", s.trim_end_matches('0').trim_end_matches('.'))
}

/// One line of the report.
pub fn check_line(ok: bool, name: &str, note: &str) -> String {
    format!("{}  {name:<34} {note}", if ok { "PASS" } else { "FAIL" })
}

/// The count of Start presses the test core keeps as its battery save: its first four bytes.
pub fn battery_count(bytes: &[u8]) -> u32 {
    bytes.first_chunk::<4>().map_or(0, |b| u32::from_le_bytes(*b))
}

/// What a server child says it started: the runner's process.
pub fn runner_from_output(text: &str) -> Option<u32> {
    // A line is only whole once it has its end.
    let rest = &text[text.find("PIDS ")? + 5..];
    let line = &rest[..rest.find('\n')?];
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    v.get("runner")?.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// Whether a battery save kept what the game had counted, give or take the last press.
pub fn save_kept(counted: u32, kept: u32) -> bool {
    counted > 0 && kept >= counted.saturating_sub(1) && kept > 0
}

struct Report {
    failed: usize,
}

impl Report {
    fn check(&mut self, name: &str, ok: bool, note: &str) {
        if !ok {
            self.failed += 1;
        }
        println!("{}", check_line(ok, name, note));
    }
}

/// Ends each process in turn and says what comes of it.
pub fn chaos(args: &[String]) -> Result<(), String> {
    let p = parse("chaos", &[GAME_FLAGS, RIG_FLAGS, CHAOS_FLAGS], args)?;
    let flags = RigFlags::from_parsed(&p)?;
    let child = p.is_on("server-child");
    let args = args.to_vec();
    crate::runtime()?.block_on(async move {
        if child {
            return server_child(flags).await;
        }
        let rig = Rig::start(flags, &[("every", "3600")]).await?;
        let r = scenario(&rig, &args).await;
        rig.close().await;
        r
    })
}

/// A server for the last test to kill.
async fn server_child(mut flags: RigFlags) -> Result<(), String> {
    flags.browser.clear();
    let rig = Rig::start(flags, &[]).await?;
    let ids = serde_json::to_string(&rig.session().processes()).map_err(|e| e.to_string())?;
    println!("PIDS {ids}");
    tokio::time::sleep(Duration::from_secs(10 * 60)).await;
    rig.close().await;
    Ok(())
}

async fn scenario(rig: &Rig, args: &[String]) -> Result<(), String> {
    let mut rep = Report { failed: 0 };
    if !wait_for_new_frames(rig, Duration::from_secs(60)).await {
        return Err("no picture to begin with".into());
    }

    // Sound and video encoders end by themselves.
    let (gap, ok) = kill_and_time(rig, |p| p.video).await;
    rep.check("the video encoder is killed", ok, &format!("picture back after {}, encoder restarted", show_duration(gap)));
    let before = rig.session().processes().audio;
    if before != 0 {
        kill(before);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let after = rig.session().processes().audio;
        rep.check("the sound encoder is killed", after != 0 && after != before, &format!("was {before}, now {after}"));
    } else {
        rep.check("the sound encoder is killed", false, "there wasn't one: this FFmpeg has no Opus");
    }

    // The browser goes away and comes back: a closed tab, or a crash.
    if !rig.flags.browser.is_empty() {
        rig.stop_browser().await;
        let mut paused = false;
        let end = Instant::now() + Duration::from_secs(20);
        while !paused && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(200)).await;
            paused = rig.session().stats().paused;
        }
        let ok = rig.start_browser().await.is_ok() && wait_for_new_frames(rig, Duration::from_secs(30)).await;
        rep.check("the browser is killed", ok && paused, &format!("the game paused meanwhile: {paused}, and carried on when it came back"));
    }

    // A network that goes away for a while, as when a laptop changes networks.
    if let Some(relay) = &rig.relay {
        for secs in [2u64, 8] {
            let (beat, _) = rig.beat_now();
            relay.blocked.store(true, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(secs)).await;
            relay.blocked.store(false, Ordering::Relaxed);
            let t = Instant::now();
            let ok = wait_for_new_frames(rig, Duration::from_secs(30)).await;
            let (now, _) = rig.beat_now();
            let back = Duration::from_millis(t.elapsed().as_millis().div_ceil(100) as u64 * 100);
            rep.check(
                &format!("the network is out for {secs} s"),
                ok,
                &format!("picture back {} after it returned; reconnects {} to {}", show_duration(back), beat.reconnects, now.reconnects),
            );
        }
    }

    // The runner dies. What was written stays, and the game can start again from it.
    let saves = press_start_then_wait_for_save(rig).await;
    let sess = rig.session();
    kill(sess.processes().runner);
    let ended = tokio::time::timeout(Duration::from_secs(15), sess.done()).await.is_ok();
    rep.check("the runner is killed", ended, if ended { "the game ended and the player is told why" } else { "the session never noticed" });
    let kept = battery_count(&std::fs::read(Path::new(&rig.flags.game.save).join("save.srm")).unwrap_or_default());
    rep.check("its battery save survives", save_kept(saves, kept), &format!("the game had counted {saves} presses; the file says {kept}"));
    match rig.restart_game().await {
        Err(e) => rep.check("the game starts again", false, &e),
        Ok(()) => {
            if !rig.flags.browser.is_empty() {
                rig.stop_browser().await;
                let _ = rig.start_browser().await;
            }
            let ok = wait_for_new_frames(rig, Duration::from_secs(30)).await;
            rep.check("the game starts again", ok, "picture back on a new session");
            rig.session().stop().await;
        }
    }
    rig.stop_browser().await;

    // The server dies, and nothing it started may be left behind.
    let runner = server_dies(args).await?;
    let left = runner.is_some_and(alive);
    rep.check(
        "the server is killed",
        runner.is_some_and(|r| r != 0) && !left,
        &format!("its runner {} is alive: {left}", runner.unwrap_or(0)),
    );

    if rep.failed > 0 {
        return Err(format!("{} of them failed", rep.failed));
    }
    Ok(())
}

/// Starts this program as a server, waits for it to say what it started, kills it, and gives back
/// the runner it started.
async fn server_dies(args: &[String]) -> Result<Option<u32>, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(me)
        .arg("chaos")
        .arg("-server-child")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("no output from the server")?).lines();
    let mut seen = String::new();
    let mut runner = None;
    let read = async {
        while let Ok(Some(l)) = lines.next_line().await {
            seen.push_str(&l);
            seen.push('\n');
            if let Some(r) = runner_from_output(&seen) {
                runner = Some(r);
                return;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(60), read).await;
    let _ = child.kill().await;
    let _ = child.wait().await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    Ok(runner)
}

/// Ends a process and says how long the picture was stopped for, and whether it came back with a
/// new process in its place.
async fn kill_and_time(rig: &Rig, pick: fn(&ProcessIds) -> u32) -> (Duration, bool) {
    let p = pick(&rig.session().processes());
    if p == 0 {
        return (Duration::ZERO, false);
    }
    let start = Instant::now();
    kill(p);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (before, _) = rig.beat_now();
    while start.elapsed() < Duration::from_secs(20) {
        let (now, _) = rig.beat_now();
        if now.frames > before.frames + 5 {
            let ms = start.elapsed().as_millis().div_ceil(10) as u64 * 10;
            return (Duration::from_millis(ms), pick(&rig.session().processes()) != p);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    (start.elapsed(), false)
}

/// Waits for the page to say the picture is moving.
async fn wait_for_new_frames(rig: &Rig, limit: Duration) -> bool {
    let (mut before, _) = rig.beat_now();
    let end = Instant::now() + limit;
    while Instant::now() < end {
        let (now, ago) = rig.beat_now();
        if now.frames > before.frames + 10 && ago < Duration::from_secs(1) {
            return true;
        }
        // A new browser counts from nothing.
        if now.frames < before.frames {
            before = now;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// Uses the test core's counter of Start presses, which is its battery save, and waits for one to
/// reach the disc. It says how many there have been.
async fn press_start_then_wait_for_save(rig: &Rig) -> u32 {
    let sess = rig.session();
    let mut count = 0u32;
    for _ in 0..5 {
        sess.input(&input_message(ipc::INPUT_SIZE, 1 << engine::BUTTON_START));
        tokio::time::sleep(Duration::from_millis(100)).await;
        sess.input(&input_message(ipc::INPUT_SIZE, 0));
        tokio::time::sleep(Duration::from_millis(100)).await;
        count += 1;
    }
    // Battery saves go out every half a minute when something has changed.
    let path = Path::new(&rig.flags.game.save).join("save.srm");
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end {
        let on_disc = battery_count(&std::fs::read(&path).unwrap_or_default());
        if on_disc >= count {
            return on_disc;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_pass_or_fail_with_the_name_padded() {
        let line = check_line(true, "the runner is killed", "ok");
        assert!(line.starts_with("PASS  the runner is killed "));
        assert_eq!(line.len(), "PASS  ".len() + 34 + " ok".len());
        assert_eq!(check_line(false, "x", "no"), format!("FAIL  {:<34} no", "x"));
    }

    #[test]
    fn durations_read_as_a_person_would() {
        assert_eq!(show_duration(Duration::from_millis(340)), "340ms");
        assert_eq!(show_duration(Duration::from_millis(1200)), "1.2s");
        assert_eq!(show_duration(Duration::from_millis(2000)), "2s");
        assert_eq!(show_duration(Duration::from_millis(1230)), "1.23s");
        assert_eq!(show_duration(Duration::ZERO), "0ms");
    }

    #[test]
    fn the_battery_save_is_a_little_endian_count_and_a_short_file_is_none() {
        assert_eq!(battery_count(&[5, 0, 0, 0, 9, 9]), 5);
        assert_eq!(battery_count(&[0, 1, 0, 0]), 256);
        assert_eq!(battery_count(&[1, 2, 3]), 0);
        assert_eq!(battery_count(&[]), 0);
    }

    #[test]
    fn a_save_survives_if_it_kept_all_but_at_most_the_last_press() {
        assert!(save_kept(5, 5));
        assert!(save_kept(5, 4));
        assert!(!save_kept(5, 3));
        assert!(!save_kept(0, 7));
        assert!(!save_kept(1, 0));
    }

    #[test]
    fn what_the_server_child_started_is_read_from_its_first_whole_line() {
        let out = "probe page: http://127.0.0.1:1/\nPIDS {\"runner\":4242,\"video\":7,\"audio\":0,\"videoStarts\":1}\n";
        assert_eq!(runner_from_output(out), Some(4242));
        assert_eq!(runner_from_output("PIDS {\"runner\":4242"), None, "a line still being written waits");
        assert_eq!(runner_from_output("nothing yet\n"), None);
        assert_eq!(runner_from_output("PIDS not json\n"), None);
    }
}
