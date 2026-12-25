// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Connecting viewers: the hello, seats, controllers, the viewer limit, motion, touch and rumble,
//! through the real runner and its test core and an in-memory WebSocket.

use std::time::Duration;

use wittyplay_ipc as ipc;

use crate::hello::{CODE_BAD_HELLO, CODE_SEAT_TAKEN, END_STOPPED};
use crate::testkit::*;
use crate::viewer::{MAX_VIEWERS, WS_PCM, WS_VIDEO};
use crate::wsv2::{WebSocket, WsKind};

fn tmp() -> std::path::PathBuf {
    tempfile::tempdir().unwrap().keep()
}

/// A WebSocket that doesn't say hello first, or says a bad one, is told so.
#[tokio::test(flavor = "multi_thread")]
async fn a_web_socket_must_say_hello_first() {
    let Some(m) = manager(false) else { return };
    let (s, _d) = start_game(&m, tmp(), false).await;
    for first in [r#"{"type":"hello","v":1}"#, "not json"] {
        let mut c = dial_hello(&s, first);
        let e = c.next(Duration::from_secs(10)).await.expect("an answer");
        assert!(String::from_utf8_lossy(&e.data).contains(CODE_BAD_HELLO), "{first}: got {}", String::from_utf8_lossy(&e.data));
    }
    s.stop().await;
}

/// An app that queued a pad state or a keyframe request while its socket was opening sends them
/// before the hello. They're skipped, and the stream starts.
#[tokio::test(flavor = "multi_thread")]
async fn binary_before_the_hello_is_skipped() {
    let Some(m) = manager(false) else { return };
    let (s, _d) = start_game(&m, tmp(), false).await;
    let (client, server) = pair();
    let s2 = s.clone();
    tokio::spawn(async move { s2.serve_stream(server, false, None, 0).await });
    let (rd, wr) = client.split();
    let mut c = Client { tx: wr.0, rx: rd.0, held: Vec::new(), binaries: 0 };
    c.binary(&[0xF7]).await;
    c.binary(&[0u8; 13]).await;
    c.tx.send(crate::wsv2::WsMessage { kind: WsKind::Text, data: br#"{"type":"hello","v":2}"#.to_vec() }).await.unwrap();
    let d = c.event("stream").await;
    assert_eq!(d["type"], "stream");
    s.stop().await;
}

/// Someone who joined with a code has the players it gave them, whatever their hello says, and can't take another's.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_cannot_take_a_player() {
    let Some(m) = manager(false) else { return };
    let (s, _d) = start_game(&m, tmp(), false).await;
    let mut host = dial_hello(&s, r#"{"type":"hello","v":2,"seats":[0]}"#);
    host.event("stream").await;
    let (client, server) = pair();
    let s2 = s.clone();
    tokio::spawn(async move { s2.serve_stream(server, false, Some(vec![1]), 7).await });
    let (rd, wr) = client.split();
    let mut guest = Client { tx: wr.0, rx: rd.0, held: Vec::new(), binaries: 0 };
    let hello = br#"{"type":"hello","v":2,"seats":[0],"guest":false}"#.to_vec();
    guest.tx.send(crate::wsv2::WsMessage { kind: WsKind::Text, data: hello }).await.unwrap();
    let d = guest.event("stream").await;
    let mine: Vec<_> = d["seats"].as_array().unwrap().iter().filter(|x| x["you"] == true).map(|x| x["port"].clone()).collect();
    assert_eq!(mine, [serde_json::json!(1)], "{d}");
    let take = br#"{"type":"seats","ports":[0],"take":true}"#.to_vec(); // the host's
    guest.tx.send(crate::wsv2::WsMessage { kind: WsKind::Text, data: take }).await.unwrap();
    let e = guest.event("error").await;
    assert_eq!(e["code"], "bad-seat", "{e}");
    s.stop().await;
}

/// The starter may give any player to anybody while the game runs: two people, each with their own device.
#[tokio::test(flavor = "multi_thread")]
async fn two_people_swap_players_mid_game() {
    let Some(m) = manager(false) else { return };
    let (s, _d) = start_game(&m, tmp(), false).await;
    let dial = |person: i64, seats: Option<Vec<i32>>| {
        let (client, server) = pair();
        let s2 = s.clone();
        tokio::spawn(async move { s2.serve_stream(server, false, seats, person).await });
        let (rd, wr) = client.split();
        Client { tx: wr.0, rx: rd.0, held: Vec::new(), binaries: 0 }
    };
    let (mut ann, mut ben) = (dial(1, None), dial(2, Some(vec![1])));
    let hello = |device: &str| crate::wsv2::WsMessage {
        kind: WsKind::Text,
        data: format!(r#"{{"type":"hello","v":2,"device":"{device}","seats":[0]}}"#).into_bytes(),
    };
    ann.tx.send(hello("ann")).await.unwrap();
    ann.event("stream").await;
    ben.tx.send(hello("ben")).await.unwrap();
    ben.event("stream").await;
    // Ben takes the first player and Ann the second.
    s.reseat(2, Some(0));
    s.reseat(1, Some(1));
    let mine = |d: &serde_json::Value| {
        d["seats"].as_array().unwrap().iter().filter(|x| x["you"] == true).map(|x| x["port"].clone()).collect::<Vec<_>>()
    };
    let mut last = Vec::new();
    for _ in 0..6 {
        last = mine(&ben.event("seats").await);
        if last == [serde_json::json!(0)] {
            break;
        }
    }
    assert_eq!(last, [serde_json::json!(0)]);
    // Ben watches only from now on.
    s.reseat(2, Some(-1));
    s.stop().await;
}

/// A phone held as a controller gets no picture or sound, and nobody watching means the game waits,
/// whatever controllers are connected.
#[tokio::test(flavor = "multi_thread")]
async fn a_controller_only_gets_no_picture() {
    let Some(m) = manager(false) else { return };
    let (s, _d) = start_game(&m, tmp(), false).await;
    let mut c = dial_hello(&s, r#"{"type":"hello","v":2,"watch":false,"seats":[1]}"#);
    let d = c.event("stream").await;
    assert!(d["video"].as_str().unwrap_or("").is_empty() && d["audio"].as_str().unwrap_or("").is_empty(), "a controller's stream: {d}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    while let Ok(m) = c.rx.try_recv() {
        assert!(m.kind != WsKind::Binary, "pictures or sound sent to a controller");
    }
    assert!(s.view().paused, "with nobody watching, the game waits");
    s.stop().await;
}

/// One account can open a game once and then connect to it without end. Over the limit the oldest
/// goes, so a reload or another device simply carries on.
#[tokio::test(flavor = "multi_thread")]
async fn a_game_takes_only_so_many_viewers_over_web_socket() {
    let Some(m) = manager(false) else { return };
    let (s, _d) = start_game(&m, tmp(), false).await;
    let mut clients = Vec::new();
    for i in 0..MAX_VIEWERS + 6 {
        clients.push(dial(&s, "jpeg", "pcm"));
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while s.snapshot_viewers().len() < (i + 1).min(MAX_VIEWERS) && std::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let n = s.snapshot_viewers().len();
    assert!(n <= MAX_VIEWERS, "{n} viewers, most allowed {MAX_VIEWERS}");
    // The first was let go and told: its stream ends.
    let first = &mut clients[0];
    let end = std::time::Instant::now() + Duration::from_secs(5);
    let mut closed = false;
    while std::time::Instant::now() < end {
        if let Ok(None) = tokio::time::timeout(Duration::from_millis(500), first.rx.recv()).await {
            closed = true;
            break;
        }
    }
    assert!(closed, "the oldest viewer is still connected");
    s.stop().await;
}

/// Two devices of one account in one game: one holding the first player, and another that asks for
/// the same player. The second is refused it, its presses don't reach the game, and the first's
/// rumble isn't sent to it. (Both over a WebSocket; WebRTC is covered by the loopback tests.)
#[tokio::test(flavor = "multi_thread")]
async fn two_devices_share_a_game_by_seats() {
    let Some(m) = manager(true) else { return };
    if !(m.config().have_encoder)("libx264") && !(m.config().have_encoder)("libopenh264") {
        skip("this FFmpeg has no H.264 encoder");
        return;
    }
    let save = tmp();
    let (s, _d) = start_game(&m, save.clone(), false).await;
    let mut tv = dial_hello(
        &s,
        r#"{"type":"hello","v":2,"device":"tv-1","name":"Living room","seats":[0],"video":["h264"],"audio":["pcm"],"display":{"hz":60}}"#,
    );
    let d = tv.event("stream").await;
    assert!(
        d["seats"].as_array().is_some_and(|l| l.len() == 1 && l[0]["you"] == true && l[0]["port"] == 0),
        "the TV should hold the first player: {d}"
    );
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while s.view().pace != 60.0 && std::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(s.view().pace, 60.0, "pacing to the TV");

    let mut phone =
        dial_hello(&s, r#"{"type":"hello","v":2,"device":"phone-1","name":"Phone","seats":[0],"video":["h264"],"audio":["pcm"]}"#);
    let desc = phone.event("stream").await;
    assert!(desc["transport"] == "websocket" && desc["video"] == "h264" && desc["audio"] == "pcm", "the phone's stream: {desc}");
    let e = phone.event("error").await;
    assert!(e["code"] == CODE_SEAT_TAKEN && e["port"] == 0, "the first player is the TV's: {e}");
    let seats = tv.event("seats").await;
    assert_eq!(seats["seats"].as_array().map(Vec::len), Some(1), "the TV hears who has which player: {seats}");
    // The phone's picture starts with a keyframe, in the WebSocket's framing.
    let key = phone.binary_starting(WS_VIDEO).await;
    assert!(
        key[1] & 1 == 1 && key[10..].starts_with(&[0, 0, 0, 1]),
        "the first frame is a keyframe in Annex B, after flags, frame number and time"
    );
    let pcm = phone.binary_starting(WS_PCM).await;
    assert_ne!(u32::from_le_bytes(pcm[1..5].try_into().unwrap()), 0, "PCM says its rate");

    // The phone presses Start twice, which the game never sees; the TV presses it once.
    for _ in 0..2 {
        phone.binary(&input(0, 1 << 3)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        phone.binary(&input(0, 0)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tv.binary(&input(0, 1 << 3)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    tv.binary(&input(0, 0)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    // The TV presses A, and the test core rumbles the first player: only the TV hears it.
    tv.binary(&input(0, 1 << 8)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    tv.binary(&input(0, 0)).await;
    let r = tv.event("rumble").await;
    assert_eq!(r["strength"], 0xffff, "rumble: {r}");
    assert!(!phone.saw_event("rumble").await, "the phone doesn't hold the first player, so it mustn't shake");
    // Stats, when asked for.
    phone.text(r#"{"type":"stats","on":true}"#).await;
    let st = phone.event("stats").await;
    assert!(st["conn"]["transport"] == "websocket" && st["conn"]["video"] == "h264", "stats: {st}");
    // Taking the player hands it over.
    phone.text(r#"{"type":"seats","ports":[0],"take":true}"#).await;
    let end = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let seats = tv.event("seats").await;
        if seats["seats"].as_array().is_some_and(|l| l.iter().all(|x| x["you"] != true)) {
            break;
        }
        assert!(std::time::Instant::now() < end, "the phone never took the first player");
    }
    s.stop().await;
    let ram = std::fs::read(save.join("save.srm")).unwrap();
    assert_eq!(u32::from_le_bytes(ram[..4].try_into().unwrap()), 1, "Start presses: only the TV's one");
    let e = phone.event("ended").await;
    assert_eq!(e["code"], END_STOPPED);
}

/// Everything a full controller and a touch screen carry, through the real runner to the test core
/// and back: two fingers at once, a player's motion, a light, a sixth player, and rumble that names
/// its motor, says how long it lasts and is said again while it does.
#[tokio::test(flavor = "multi_thread")]
async fn touch_motion_lights_rumble_and_a_sixth_player() {
    let Some(m) = manager(false) else { return };
    let save = tmp();
    let (s, _d) = start_game(&m, save.clone(), false).await;
    let mut c = dial_hello(&s, r#"{"type":"hello","v":2,"device":"pad-1","seats":[0,5],"audio":["pcm"]}"#);
    let d = c.event("stream").await;
    assert_eq!(d["seats"].as_array().map(Vec::len), Some(2), "the first and sixth players: {}", d["seats"]);
    // The test core asks for the first player's motion as soon as it runs.
    let mut mo = c.event("motion").await;
    while mo["port"].is_null() {
        mo = c.event("motion").await;
    }
    assert!(mo["port"] == 0 && mo["accel"] == true && mo["gyro"] == true && mo["hz"] == 60, "motion wanted: {mo}");
    let mut motion = vec![0u8; ipc::MOTION_SIZE];
    motion[0] = 0xE1;
    motion[1] = 0;
    motion[2..4].copy_from_slice(&4096u16.to_le_bytes()); // 1 g to the right
    c.binary(&motion).await;
    c.binary(&[0xFE, 2, 1, 1, 0, 0, 0, 0, 2, 1, 0x10, 0x27, 0xF0, 0xD8]).await;
    async fn press(c: &Client, port: u8, buttons: u16) {
        c.binary(&input(port, buttons)).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    press(&c, 5, 1 << 3).await; // Start, sixth player
    press(&c, 5, 0).await;
    press(&c, 0, 1 << 2).await; // Select lights LED 0
    let e = c.event("led").await;
    assert!(e["index"] == 0 && e["state"] == 1, "led: {e}");
    press(&c, 0, 0).await;
    let e = c.event("led").await;
    assert_eq!(e["state"], 0, "led off: {e}");
    c.binary(&input(0, 1 << 8)).await; // A: the strong motor while held
    let first = c.event("rumble").await;
    assert!(
        first["motor"] == "strong"
            && first["effect"] == 0
            && first["strength"] == 0xffff
            && first["ms"] == crate::haptics::RUMBLE_HOLD.as_millis() as u64,
        "rumble: {first}"
    );
    let again = c.event("rumble").await; // said again while it lasts
    assert_eq!(again["strength"], 0xffff, "renewed: {again}");
    c.binary(&input(0, 0)).await;
    loop {
        let e = c.event("rumble").await;
        if e["strength"] == 0 {
            assert_eq!(e["ms"], 0, "stopping: {e}");
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.stop().await;
    let ram = std::fs::read(save.join("save.srm")).unwrap();
    assert_eq!(u32::from_le_bytes(ram[4..8].try_into().unwrap()), 1, "the sixth player's Start presses");
    assert_eq!(ram[8], 2, "fingers at once");
    let ax = i16::from_le_bytes(ram[10..12].try_into().unwrap());
    assert!((975..=985).contains(&ax), "accelerometer X: {ax} hundredths of m/s², want 981");
}

/// The stream takes as many players as the runner does.
#[test]
fn players_are_as_many_as_the_runner_takes() {
    assert_eq!(crate::MAX_PLAYERS, wittyplay_engine::MAX_PORTS);
}

/// A WebSocket's frames wait in a queue, and how long they wait is the network's own word on how
/// full it is. The client says how late frames arrive too: it reports twice a second and the server
/// looks four times, so the report stands for a second, and a delay that stays up brings the rate
/// down.
#[tokio::test]
async fn a_web_socket_falling_behind_brings_the_rate_down() {
    use crate::session::{Manager, Session};
    use crate::viewer::{Transport, Viewer, WsQueue};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    let m = Manager::new(crate::Config::default());
    let s = Session::new(m.inner.clone(), "x".into(), crate::Options::default(), m.config());
    let q = Arc::new(WsQueue::default());
    let v = Viewer::new(&s, crate::Hello::default(), "h264".into(), Transport::Ws { q: q.clone() }, String::new());
    let Some(long_ago) = std::time::Instant::now().checked_sub(Duration::from_secs(60)) else {
        skip("this machine started less than a minute ago");
        return;
    };
    *v.connected.lock().unwrap() = long_ago;
    let (mut worst, mut dropped0, mut sent0) = (Duration::ZERO, 0i64, 0i64);
    s.report_queue(&v, &q, &mut worst, &mut dropped0, &mut sent0); // nothing said yet: the network's own time is the best seen
    assert_eq!(s.rates.rate(), 1.0, "nothing to act on yet");
    s.client_text(&v, br#"{"type":"report","delayMs":300}"#);
    for _ in 0..6 {
        s.report_queue(&v, &q, &mut worst, &mut dropped0, &mut sent0);
    }
    let r = s.rates.rate();
    assert!(r < 1.0, "a delay that stays at 300 ms should bring the rate down: {r}");
    // A report that only says the screen's rate leaves the delay as it was.
    s.client_text(&v, br#"{"type":"report","hz":59.94}"#);
    assert_eq!(v.client_delay.load(Ordering::Relaxed), 300_000_000, "a report without delayMs mustn't reset it");
    // A report goes stale after a second, so a client that stops saying it's late isn't held to it.
    v.client_delay_at.store(crate::unix_nanos() - 2_000_000_000, Ordering::Relaxed);
    worst = Duration::ZERO;
    s.report_queue(&v, &q, &mut worst, &mut dropped0, &mut sent0);
    assert_ne!(v.client_delay.load(Ordering::Relaxed), 0, "the last report is kept, only not used");
}
