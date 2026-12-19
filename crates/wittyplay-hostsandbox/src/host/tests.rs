// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

#[cfg(unix)]
use std::path::Path;
use std::time::Duration;

#[cfg(unix)]
use wittyplay_docker::{CONTAINER_BIOS, CONTAINER_PROGRAM, CONTAINER_ROM, CONTAINER_SAVES, LOCAL_NETWORK, Request, Spec, build};

use super::encoder::encoder_args;
use super::game::{ended_at_once, fall_back_to_processor};
use super::plan::Plan;
#[cfg(unix)]
use super::plan::{plan_for, within};
use super::runtime::tail_file;

/// A macOS host's plan: the paths of this machine are Unix's.
#[cfg(unix)]
fn host_spec(dir: &Path) -> Spec {
    let p = |rest: &str| dir.join(rest).to_string_lossy().into_owned();
    build(Request {
        session_id: "0123456789abcdef0123456789abcdef".into(),
        user_id: 7,
        emulator: "dolphin".into(),
        rom: p("games/a game.iso"),
        save_dir: p("saves"),
        bios_dir: p("bios"),
        program_dir: p("app"),
        cmd: vec![
            format!("{CONTAINER_PROGRAM}/Dolphin.app/Contents/MacOS/Dolphin"),
            "-u".into(),
            format!("{CONTAINER_SAVES}/config"),
            format!("--bios={CONTAINER_BIOS}"),
            "-e".into(),
            format!("{CONTAINER_ROM}/a game.iso"),
        ],
        env: vec![format!("DOLPHIN_EMU_USERPATH={CONTAINER_SAVES}/config")],
        stream: "pipe".into(),
        network: "x".into(),
        rtp_host: "127.0.0.1".into(),
        rtp_video: 5100,
        rtp_audio: 5102,
        input_token: "k".repeat(32),
        host: true,
        width: 1280,
        height: 720,
        fps: 60,
        kbps: 6000,
        encoder: "videotoolbox".into(),
        limits: wittyplay_docker::Limits { uid: 1000, ..Default::default() },
        ..Request::default()
    })
    .unwrap()
}

/// A spec built for a container's paths runs here with this machine's own: the program from its installed
/// folder, the game, the save folder and the BIOS folder, in arguments and variables.
#[test]
#[cfg(unix)]
fn plan_turns_container_paths_into_this_machines() {
    let dir = tempfile::tempdir().unwrap();
    let s = host_spec(dir.path());
    let p = plan_for(&s).unwrap();
    let (mut app, mut saves, mut bios, mut rom) = (String::new(), String::new(), String::new(), String::new());
    for m in &s.mounts {
        if m.target == CONTAINER_PROGRAM {
            app = m.source.clone();
        } else if m.target == CONTAINER_SAVES {
            saves = m.source.clone();
        } else if m.target == CONTAINER_BIOS {
            bios = m.source.clone();
        } else {
            rom = m.source.clone();
        }
    }
    let at = |base: &str, rest: &str| Path::new(base).join(rest).to_string_lossy().into_owned();
    let want = Path::new(&app).join("Dolphin.app").join("Contents").join("MacOS").join("Dolphin").to_string_lossy().into_owned();
    assert_eq!(p.program, want);
    assert_eq!(p.args, ["-u".to_string(), at(&saves, "config"), format!("--bios={bios}"), "-e".into(), rom]);
    assert!(p.env.contains(&format!("DOLPHIN_EMU_USERPATH={}", at(&saves, "config"))), "env {:?}", p.env);
    for kv in &p.env {
        assert!(!kv.starts_with("WITTYPLAY_") && !kv.starts_with("DISPLAY="), "the emulator was given the stream's own variable {kv}");
    }
    assert!(p.rtp_video == 5100 && p.rtp_audio == 5102 && p.width == 1280 && p.fps == 60 && p.encoder == "videotoolbox", "stream {p:?}");
    assert_eq!((p.memory_mb, p.pids), (4096, 512));
}

/// Only a spec for this machine, sending to loopback, with its program inside its own folder.
#[test]
#[cfg(unix)]
fn plan_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let s = host_spec(dir.path());
    let mut bad = s.clone();
    bad.host = false;
    bad.network = LOCAL_NETWORK.into();
    assert!(plan_for(&bad).is_err(), "a spec that isn't for this machine was taken");
    let mut out = s.clone();
    out.cmd[0] = "/usr/bin/somewhere-else".into();
    assert!(plan_for(&out).is_err(), "a program outside the installed folder was taken");
    let r = build(Request {
        session_id: "0123456789abcdef0123456789abcdef".into(),
        emulator: "x".into(),
        host: true,
        rtp_host: "10.0.0.2".into(),
        stream: "pipe".into(),
        ..Request::default()
    });
    assert!(r.is_err(), "an emulator on this machine streaming off loopback was built");
    let mut none = s.clone();
    none.cmd.clear();
    assert!(plan_for(&none).is_err());
    assert!(within("/a/b", "/a/b/c") && within("/a/b", "/a/b") && !within("/a/b", "/a/bc") && !within("/a/b", "/a/b/../c"));
}

#[test]
fn encoder_args_for_this_machine() {
    let inputs: Vec<String> = ["-f", "rawvideo", "-i", "pipe:0", "-f", "s16le", "-i", "pipe:3"].iter().map(|s| s.to_string()).collect();
    let a = encoder_args(&inputs, "", 60, 6000, 5100, 5102).join(" ");
    for want in [
        "-c:v libx264",
        "-tune zerolatency",
        "-bf 0",
        "-g 60",
        "-b:v 6000k",
        "-bufsize 1500k",
        "rtp://127.0.0.1:5100?pkt_size=1200",
        "-c:a libopus",
        "-frame_duration 10",
        "rtp://127.0.0.1:5102?pkt_size=1200",
    ] {
        assert!(a.contains(want), "missing {want:?} in {a}");
    }
    assert!(
        encoder_args(&[], "videotoolbox", 30, 3000, 1, 2).join(" ").contains("h264_videotoolbox -realtime 1"),
        "VideoToolbox isn't asked for real time"
    );
    for (enc, codec) in [("nvenc", "h264_nvenc"), ("qsv", "h264_qsv"), ("amf", "h264_amf")] {
        assert!(encoder_args(&[], enc, 30, 3000, 1, 2).join(" ").contains(codec));
    }
    assert!(encoder_args(&[], "x264", 30, 300, 1, 2).join(" ").contains("-bufsize 100k"));
}

/// A graphics card's encoder that stops by itself straight after starting never worked: the processor takes
/// over. One that was stopped on purpose, or ran for a while, or is the processor's own, is started again as it
/// is.
#[test]
fn a_graphics_cards_encoder_that_ends_at_once_gives_way_to_the_processor() {
    let ms = Duration::from_millis;
    for (encoder, ran, asked, want) in [
        ("nvenc", ms(400), false, true),
        ("qsv", Duration::from_secs(4), false, true),
        ("nvenc", ms(400), true, false),
        ("nvenc", Duration::from_secs(60), false, false),
        ("x264", ms(400), false, false),
        ("", ms(400), false, false),
    ] {
        assert_eq!(ended_at_once(encoder, ran, asked), want, "{encoder:?} after {ran:?}, asked {asked}");
    }
    let mut p = Plan { encoder: "nvenc".into(), ..Plan::default() };
    assert!(fall_back_to_processor(&mut p));
    assert_eq!(p.encoder, "x264", "after a failure the encoder is {:?}", p.encoder);
    assert!(!fall_back_to_processor(&mut p));
}

#[test]
fn logs_are_the_tail_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.log");
    std::fs::write(&f, "one\ntwo\nthree\nfour\n").unwrap();
    assert_eq!(tail_file(&f, 2).unwrap(), "three\nfour");
    assert_eq!(tail_file(&f, 0).unwrap(), "one\ntwo\nthree\nfour");
    let big = "x".repeat(100 << 10);
    std::fs::write(&f, format!("{big}\nlast\n")).unwrap();
    assert!(tail_file(&f, 0).unwrap().len() <= 64 << 10);
    assert!(tail_file(&f, 1).unwrap() == "last");
}

/// What the runtime does without a running emulator: it takes no images, names its one network, refuses a spec
/// that isn't for this machine, and knows nothing it wasn't given.
#[cfg(unix)]
#[tokio::test]
async fn the_runtime_refuses_what_isnt_its_own() {
    use wittyplay_docker::{HOST_NETWORK, NetworkSpec, Runtime};
    let dir = tempfile::tempdir().unwrap();
    let h = super::Host::new(dir.path());
    h.pull("anything:latest").await.unwrap();
    assert_eq!(h.ensure_network(&NetworkSpec::default()).await.unwrap().id, HOST_NETWORK);
    let mut s = host_spec(dir.path());
    s.host = false;
    assert!(h.create(&s).await.is_err());
    assert!(h.inspect("host-0-0").await.is_err());
    assert!(h.logs("host-0-0", 10).await.is_err());
    assert!(h.input("host-0-0", &[0]).is_err());
    assert!(h.list(&Default::default()).await.unwrap().is_empty());
    let st = h.available().await;
    assert!(st.rootless && st.host.starts_with("this machine"), "{st:?}");
}
