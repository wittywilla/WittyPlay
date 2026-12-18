// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// The Go meant these for the systems that have bubblewrap and systemd-run (Linux, FreeBSD): their fixtures are Unix paths,
// which are not absolute on Windows, where the checks rightly refuse them.
#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::sync::Arc;

use wittyplay_docker::{
    CONTAINER_EMU_HOME, CONTAINER_IO, CONTAINER_PROGRAM, CONTAINER_ROM, CONTAINER_SAVES, GPU, Limits, Request, Runtime, Spec, build, check,
    new_secret,
};

use crate::{Local, TOOL_DIR, args, args_limits_only};

#[cfg(unix)]
fn local_spec(mutate: impl FnOnce(&mut Request)) -> Spec {
    let mut r = Request {
        session_id: "0123456789abcdef0123456789abcdef".into(),
        user_id: 7,
        emulator: "flycast".into(),
        local: true,
        io_dir: "/tmp/wp-io-1".into(),
        rom: "/library/dc/game.chd".into(),
        save_dir: "/data/saves/7/flycast".into(),
        bios_dir: "/data/bios".into(),
        program_dir: "/data/emulators/flycast/2.4".into(),
        app_image: true,
        cmd: vec!["/opt/emulator/flycast.AppImage".into(), "/game/game.chd".into()],
        stream: "pipe".into(),
        input_token: new_secret(),
        limits: Limits { memory_mb: 2048, cpus: 1.5, pids: 256, ..Limits::default() },
        ..Request::default()
    };
    mutate(&mut r);
    build(r).unwrap()
}

#[cfg(unix)]
/// Says the flags appear in `a`, together and in order.
fn has(a: &[String], flags: &[&str]) -> bool {
    a.windows(flags.len()).any(|w| w.iter().zip(flags).all(|(x, y)| x == y))
}

/// Holds every part of the sandbox in place: a change that drops one fails here.
#[cfg(unix)]
#[test]
fn args_box_the_emulator_in() {
    let s = local_spec(|_| {});
    let a = args(&s, "/data/local/entrypoint.sh", "/opt/wittyplay/wittyplay-input-agent", "wittyplay-1").unwrap();
    assert_eq!(a[0], "systemd-run", "the limits don't come first: {:?}", &a[..3]);
    let entry = format!("{TOOL_DIR}/wittyplay-entrypoint");
    let agent = format!("{TOOL_DIR}/wittyplay-input-agent");
    let checks: Vec<(&str, Vec<&str>)> = vec![
        ("every namespace, the network included", vec!["--unshare-all"]),
        ("dies with the module", vec!["--die-with-parent"]),
        ("no capabilities", vec!["--cap-drop", "ALL"]),
        ("nothing of the module's environment", vec!["--clearenv"]),
        ("the system, read-only", vec!["--ro-bind", "/usr", "/usr"]),
        ("its own /proc", vec!["--proc", "/proc"]),
        ("its own /dev", vec!["--dev", "/dev"]),
        ("the game, read-only", vec!["--ro-bind", "/library/dc/game.chd", "/game/game.chd"]),
        ("the BIOS folder, read-only", vec!["--ro-bind", "/data/bios", "/bios"]),
        ("the emulator, read-only", vec!["--ro-bind", "/data/emulators/flycast/2.4", "/opt/emulator"]),
        ("saves, writable", vec!["--bind", "/data/saves/7/flycast", "/saves"]),
        ("the socket's folder", vec!["--bind", "/tmp/wp-io-1", CONTAINER_IO]),
        ("the entrypoint, read-only", vec!["--ro-bind", "/data/local/entrypoint.sh", &entry]),
        ("the agent, read-only", vec!["--ro-bind", "/opt/wittyplay/wittyplay-input-agent", &agent]),
        ("a memory limit", vec!["-p", "MemoryMax=2147483648"]),
        ("no swap", vec!["-p", "MemorySwapMax=0"]),
        ("a process limit", vec!["-p", "TasksMax=256"]),
        ("a processor limit", vec!["-p", "CPUQuota=150%"]),
        ("a private /tmp", vec!["--tmpfs", "/tmp"]),
        ("a private home", vec!["--tmpfs", CONTAINER_EMU_HOME]),
    ];
    for (what, flags) in checks {
        assert!(has(&a, &flags), "{what}: {flags:?} is missing from\n{}", a.join(" "));
    }
    for never in ["--share-net", "--dev-bind", "/home", "/etc/passwd", "/var", "--bind-try", "/etc"] {
        assert!(!a.iter().any(|x| x == never), "{never} is given to the sandbox");
    }
    // Writable binds: saves and the socket's folder, and nothing else.
    assert_eq!(a.iter().filter(|f| *f == "--bind").count(), 2, "writable folders");
    // The command comes last, after "--", untouched.
    assert_eq!(a[a.len() - 3..], [entry, "/opt/emulator/flycast.AppImage".to_string(), "/game/game.chd".to_string()], "the command");
    // The graphics card only when it was asked for.
    let g = args(&local_spec(|r| r.gpu = GPU { dri: true, nvidia: false }), "/e", "/a", "u").unwrap();
    assert!(has(&g, &["--dev-bind", "/dev/dri", "/dev/dri"]), "gpu");
    let n = args(&s, "/e", "/a", "u").unwrap();
    assert!(!n.iter().any(|x| x == "--dev-bind"));
}

#[cfg(unix)]
#[test]
fn args_refuse_what_isnt_local_or_is_weakened() {
    let mut s = local_spec(|_| {});
    s.privileged = true;
    assert!(args(&s, "/e", "/a", "u").is_err(), "a weakened spec was accepted");
    let d = build(Request {
        session_id: "0123456789abcdef".into(),
        user_id: 1,
        emulator: "x".into(),
        image: "ghcr.io/a/b:1@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
        rom: "/g/a.iso".into(),
        save_dir: "/s/1".into(),
        stream: "pipe".into(),
        input_token: new_secret(),
        network: "wittyplay".into(),
        rtp_host: "172.30.0.1".into(),
        rtp_video: 1,
        rtp_audio: 2,
        ..Request::default()
    })
    .unwrap();
    assert!(args(&d, "/e", "/a", "u").is_err(), "a Docker spec was run locally");
    assert!(args_limits_only(&d, "/e", "/a", "/w", 123).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn missing_says_why() {
    let none: crate::local::LookFn = Arc::new(|_| None);
    let mut r = Local::new("/nonexistent/dir");
    r.goos = Some("darwin".into());
    r.look = Some(none.clone());
    let m = r.missing();
    assert!(m.len() == 1 && m[0].contains("only Linux"), "macOS: {m:?}");
    let mut r = Local::new("/nonexistent/dir");
    r.goos = Some("linux".into());
    r.look = Some(none);
    r.agent = Some("/nonexistent/agent".into());
    let m = r.missing().join("\n");
    for want in ["bubblewrap", "systemd-run", "Xvfb", "ffmpeg", "pulseaudio", "xdotool", "wittyplay-input-agent"] {
        assert!(m.contains(want), "Linux with nothing installed doesn't mention {want}:\n{m}");
    }
    let st = r.available().await;
    assert!(!st.available && !st.error.is_empty(), "available with nothing installed: {st:?}");
    let err = r.create(&local_spec(|_| {})).await.unwrap_err();
    assert!(err.is_unavailable(), "create with nothing installed: {err}");
}

/// FreeBSD: no bubblewrap, so every container path becomes this machine's, under limits(1).
#[cfg(unix)]
#[test]
fn args_limits_only_turns_paths_into_this_machines() {
    let s = local_spec(|_| {});
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("run").to_string_lossy().into_owned();
    let a = args_limits_only(&s, "/x/entrypoint.sh", "/x/agent", &work, 123).unwrap();
    let line = a.join(" ");
    for want in [
        format!("limits -m {} env -i", s.memory_bytes),
        format!("HOME={work}/home"),
        format!("XDG_RUNTIME_DIR={work}/tmp/runtime"),
        "WITTYPLAY_ROM=/library/dc/game.chd".to_string(),
        format!("{work}/tools/wittyplay-entrypoint /data/emulators/flycast/2.4/flycast.AppImage /library/dc/game.chd"),
    ] {
        assert!(line.contains(&want), "missing {want:?} in\n{line}");
    }
    assert!(
        line.contains("WITTYPLAY_RTP_VIDEO=40492 ") && line.contains("WITTYPLAY_RTP_AUDIO=40494 "),
        "the session's RTP ports are shared:\n{line}"
    );
    assert!(
        line.contains("DISPLAY=:123 ") && line.contains(&format!("PULSE_SERVER=unix:{work}/tmp/runtime")),
        "the display or the sound server is shared:\n{line}"
    );
    // The session's own folder is left out first: on Linux a test's folder is itself under /tmp.
    let bare = line.replace(&work, "<work>");
    for c in [
        format!("={CONTAINER_ROM}/"),
        format!("={CONTAINER_SAVES}/"),
        format!(" {CONTAINER_PROGRAM}/"),
        "HOME=/home".to_string(),
        "RUNTIME_DIR=/tmp/".to_string(),
        ":/tmp/".to_string(),
    ] {
        assert!(!bare.contains(&c), "a container path {c:?} is left in\n{line}");
    }
    assert!(args_limits_only(&s, "e", "a", "relative", 123).is_err(), "a relative session folder was taken");
    assert!(args_limits_only(&s, "e", "a", &work, 0).is_err());
    check(&s).unwrap();
}

#[test]
fn the_entrypoint_is_the_images() {
    let text = std::str::from_utf8(crate::ENTRYPOINT).unwrap();
    assert!(text.starts_with("#!"), "the entrypoint is a script");
    assert!(text.contains("WITTYPLAY_STREAM"));
}

/// The whole life of a sandbox, with a stand-in for systemd-run that only sleeps.
#[cfg(unix)]
#[tokio::test]
async fn a_sandbox_starts_pauses_stops_and_goes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("systemd-run");
    std::fs::write(&fake, "#!/bin/sh\necho started\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let agent = dir.path().join("agent");
    std::fs::write(&agent, "x").unwrap();
    let mut r = Local::new(dir.path().join("work"));
    r.goos = Some("linux".into());
    r.agent = Some(agent);
    let fake2 = fake.clone();
    r.look = Some(Arc::new(move |n| Some(if n == "systemd-run" { fake2.clone() } else { "/bin/true".into() })));
    assert!(r.available().await.available);
    let s = local_spec(|_| {});
    let id = r.create(&s).await.unwrap();
    assert_eq!(r.inspect(&id).await.unwrap().state, "created");
    r.start(&id).await.unwrap();
    assert!(r.inspect(&id).await.unwrap().running);
    assert_eq!(r.list(&s.labels).await.unwrap().len(), 1);
    assert!(r.list(&[("x".to_string(), "y".to_string())].into()).await.unwrap().is_empty());
    let entry = dir.path().join("work").join("entrypoint.sh");
    assert_eq!(std::fs::read(&entry).unwrap(), crate::ENTRYPOINT);
    r.pause(&id).await.unwrap();
    assert!(r.inspect(&id).await.unwrap().paused);
    r.unpause(&id).await.unwrap();
    // The stand-in has written a line by now.
    let mut said = String::new();
    for _ in 0..50 {
        said = r.logs(&id, 10).await.unwrap();
        if said.contains("started") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(said.contains("started"), "{said:?}");
    r.stop(&id, std::time::Duration::from_secs(5)).await.unwrap();
    let i = r.inspect(&id).await.unwrap();
    assert!(!i.running && i.state == "exited");
    r.remove(&id).await.unwrap();
    assert!(matches!(r.inspect(&id).await, Err(wittyplay_docker::Error::Message(_))));
    assert!(r.pause("nope").await.is_err());
    assert!(r.ensure_network(&Default::default()).await.unwrap().internal);
}
