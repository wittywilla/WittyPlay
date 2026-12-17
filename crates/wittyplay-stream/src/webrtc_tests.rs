// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WebRTC end to end, in this process: the module's side and a test viewer (`peer_kit`, a second
//! `str0m` peer) talk over loopback UDP. Nothing leaves 127.0.0.1 and nothing plays sound.

use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use wittyplay_ipc as ipc;

use crate::hello::STREAM_VERSION;
use crate::peer_kit::{Ask, TestPeer, wait_for};
use crate::relay::RelayOptions;
use crate::session::Manager;
use crate::testkit::*;
use crate::viewer::MAX_PENDING_VIEWERS;
use crate::{Config, Hello};

fn hello() -> Hello {
    Hello { v: STREAM_VERSION, ..Hello::default() }
}

/// A viewer that asks for everything gets a picture and sound, the first event says what it is
/// getting, input sent on its data channel reaches the game, states are saved and loaded, and
/// stopping leaves the resume state and the battery save.
#[tokio::test(flavor = "multi_thread")]
async fn web_rtc_end_to_end() {
    let Some(m) = manager(true) else { return };
    let save = tempfile::tempdir().unwrap();
    let (s, _rom) = start_game(&m, save.path().to_path_buf(), false).await;
    let info = s.info();
    assert!(info.width == 256 && info.fps == 60.0 && !info.core.is_empty(), "unexpected info: {info:?}");

    let offered = TestPeer::offer(Ask::browser()).await;
    let connected = s.connect(hello(), &offered.sdp, false).await.expect("connected");
    assert_eq!(connected.stream.transport, "webrtc");
    assert_eq!(connected.stream.video, "h264");
    assert_eq!(connected.stream.audio, "opus");
    let peer = offered.answered(&connected.sdp);

    let seen = peer.seen.clone();
    wait_for(Duration::from_secs(20), "the connection", || seen.connected.load(Ordering::Acquire)).await;
    wait_for(Duration::from_secs(20), "video to arrive", || seen.video.load(Ordering::Relaxed) > 3).await;
    wait_for(Duration::from_secs(20), "audio to arrive", || seen.audio.load(Ordering::Relaxed) > 10).await;
    assert!(seen.video_bytes.load(Ordering::Relaxed) > 0);
    assert!(seen.codecs.lock().unwrap().iter().any(|c| c.contains("H264")), "codecs {:?}", seen.codecs.lock().unwrap());

    // The first event on the events channel says what the stream is.
    wait_for(Duration::from_secs(10), "the events channel", || peer.is_open("events") && peer.is_open("input")).await;
    wait_for(Duration::from_secs(10), "the first event", || seen.texts.lock().unwrap().iter().any(|(l, _)| l == "events")).await;
    let first = seen.texts.lock().unwrap().iter().find(|(l, _)| l == "events").map(|(_, t)| t.clone()).unwrap();
    let v: serde_json::Value = serde_json::from_str(&first).expect("the first event is JSON");
    assert_eq!(v["type"], "stream");
    assert_eq!(v["video"], "h264");

    // Input reaches the game through the data channel: Start counts up in the test core's save memory.
    peer.send("input", true, &input(0, 1 << 3));
    tokio::time::sleep(Duration::from_millis(200)).await;
    peer.send("input", true, &input(0, 0));
    tokio::time::sleep(Duration::from_millis(200)).await;

    s.save_state(1).await.expect("a state is saved");
    let st = std::fs::metadata(save.path().join("state-1.state")).expect("a state file");
    assert!(st.len() > 0);
    assert!(save.path().join("state-1.png").exists(), "no state picture");
    s.load_state(1).await.expect("it loads");
    assert!(s.load_state(5).await.is_err(), "loading an empty slot should fail");

    s.stop().await;
    assert!(save.path().join("auto.state").exists(), "stopping should leave a resume state");
    let ram = std::fs::read(save.path().join("save.srm")).expect("stopping should write the battery save");
    assert_eq!(u32::from_le_bytes(ram[..4].try_into().unwrap()), 1, "Start presses in save memory: input did not arrive");
    assert_eq!(m.count(), 0, "the session should be gone");
    drop(peer);

    // Resuming restores both.
    let (s2, _rom2) = start_game(&m, save.path().to_path_buf(), true).await;
    assert!(s2.info().resumed, "the second session should have resumed");
    s2.stop().await;
}

/// A controller-only viewer takes no picture and no sound, only the channels, and can drive.
#[tokio::test(flavor = "multi_thread")]
async fn a_web_rtc_controller_gets_the_channels_and_no_picture() {
    let Some(m) = manager(true) else { return };
    let save = tempfile::tempdir().unwrap();
    let (s, _rom) = start_game(&m, save.path().to_path_buf(), false).await;
    let offered = TestPeer::offer(Ask { video: false, audio: false, channels: Ask::browser().channels, rtp: false }).await;
    let connected = s.connect(Hello { watch: Some(false), ..hello() }, &offered.sdp, false).await.expect("connected");
    assert_eq!(connected.stream.video, "");
    let peer = offered.answered(&connected.sdp);
    wait_for(Duration::from_secs(10), "its channels", || peer.is_open("events") && peer.is_open("input")).await;
    assert_eq!(peer.seen.video.load(Ordering::Relaxed), 0);
    s.stop().await;
}

fn rtp_packet(seq: u16) -> Vec<u8> {
    // Version 2, marker set, payload type 96; an IDR slice's NAL header and a little of it.
    let mut p = vec![0x80, 0x80 | 96];
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(&(u32::from(seq) * 1500).to_be_bytes());
    p.extend_from_slice(&1234u32.to_be_bytes());
    p.extend_from_slice(&[0x65, 0x88, 0x84, 0x00]);
    p
}

/// Sends H.264 RTP as a container's FFmpeg would, and checks a WebRTC peer gets it, and that input
/// from the peer reaches the input callback, filtered.
#[tokio::test(flavor = "multi_thread")]
async fn relay_carries_rtp_to_web_rtc() {
    let m = Manager::new(Config { loopback_only: true, ..Config::default() });
    let (tx, inputs) = mpsc::channel::<Vec<u8>>();
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let r = m
        .start_relay(RelayOptions {
            title: "t".into(),
            emulator: "test".into(),
            width: 640,
            height: 480,
            fps: 60.0,
            bind: Some(lo),
            from: Some(lo),
            input: Some(Arc::new(move |p| {
                let _ = tx.send(p);
            })),
            ..RelayOptions::default()
        })
        .await
        .expect("a relay starts");
    assert!(m.get_relay(r.id()).is_some_and(|f| Arc::ptr_eq(&f, &r)), "not found by id");

    let offered = TestPeer::offer(Ask { video: true, audio: true, channels: vec![("input", true, None)], rtp: true }).await;
    let conn = r.connect(hello(), &offered.sdp).await.expect("connected");
    assert!(conn.stream.video == "h264" && conn.stream.audio == "opus" && conn.stream.width == 640, "stream info: {:?}", conn.stream);
    let peer = offered.answered(&conn.sdp);

    // The container's side: RTP to the relay's port, from the allowed address.
    let out = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    out.connect((lo, r.video_port())).await.unwrap();
    let sender = tokio::spawn(async move {
        let mut seq = 0u16;
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            seq = seq.wrapping_add(1);
            let _ = out.send(&rtp_packet(seq)).await;
        }
    });
    let seen = peer.seen.clone();
    wait_for(Duration::from_secs(10), "video to reach the peer", || seen.video.load(Ordering::Relaxed) > 0).await;
    assert!(r.packets() > 0, "no packets counted");

    // Input: a pad state goes through, garbage doesn't.
    wait_for(Duration::from_secs(10), "the input channel", || peer.is_open("input")).await;
    peer.send("input", true, &[1, 2, 3]); // no such shape
    let mut pad = vec![0u8; ipc::INPUT_SIZE];
    pad[1] = 1;
    peer.send("input", true, &pad);
    let got = tokio::task::spawn_blocking(move || {
        let first = inputs.recv_timeout(Duration::from_secs(5));
        let more = inputs.recv_timeout(Duration::from_millis(200));
        (first, more)
    })
    .await
    .unwrap();
    assert_eq!(got.0.expect("no input arrived").len(), ipc::INPUT_SIZE);
    assert!(got.1.is_err(), "garbage was passed on: {:?}", got.1);
    sender.abort();
    r.stop();
}

#[tokio::test]
async fn relay_refuses_public_addresses() {
    let m = Manager::new(Config::default());
    for bind in ["0.0.0.0", "8.8.8.8"] {
        let r = m.start_relay(RelayOptions { bind: Some(bind.parse().unwrap()), ..RelayOptions::default() }).await;
        assert!(r.is_err(), "bound to {bind}");
    }
}

#[tokio::test]
async fn relay_drops_strangers() {
    let m = Manager::new(Config::default());
    let r = m
        .start_relay(RelayOptions {
            bind: Some("127.0.0.1".parse().unwrap()),
            from: Some("127.0.0.2".parse().unwrap()),
            ..RelayOptions::default()
        })
        .await
        .expect("a relay starts");
    let out = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    out.connect(("127.0.0.1", r.video_port())).await.unwrap();
    for _ in 0..5 {
        let _ = out.send(&rtp_packet(1)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.packets(), 0, "{} packets from a stranger were passed on", r.packets());
    r.stop();
}

/// An offer costs a peer connection, with its socket slot and its task, whether or not anything ever
/// connects. This is only about what a hostile client can hold open: every offer past the few
/// pending ones lets the oldest go.
#[tokio::test(flavor = "multi_thread")]
async fn offers_that_never_connect_are_let_go() {
    let Some(m) = manager(true) else { return };
    let save = tempfile::tempdir().unwrap();
    let (s, _rom) = start_game(&m, save.path().to_path_buf(), false).await;
    // An offer from a peer that never answers: its own socket stays quiet.
    let offered = TestPeer::offer(Ask { video: true, audio: false, channels: Vec::new(), rtp: false }).await;
    let mux = m.udp_mux().await.expect("the sockets");
    let before = mux.peer_count();
    const OFFERS: usize = 40;
    for _ in 0..OFFERS {
        s.connect(hello(), &offered.sdp, false).await.expect("an offer is answered");
    }
    wait_for(Duration::from_secs(10), "the old offers to be let go", || mux.peer_count() <= before + MAX_PENDING_VIEWERS + 1).await;
    assert!(s.snapshot_viewers().len() <= MAX_PENDING_VIEWERS + 1, "{} viewers held", s.snapshot_viewers().len());
    s.stop().await;
}
