// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The standalone emulators, from the routes down to the container spec, on a Docker that is only a fake (Go's
//! rpc/docker_test.go and api/emulators_test.go). Nothing here reaches a network or plays a sound, and no emulator
//! is started: what would be started is the spec the fake keeps.

use super::*;
use crate::api::docker::*;
use crate::api::emulators::do_play_game_emulator;
use crate::api::games::Req;
use crate::play::docker::launch::{LaunchError, LaunchOptions};
use crate::play::game::ROUTE_BASE;
use crate::play::testkit::{game, setup, wait_for};
use crate::web::Who;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use wittyplay_docker::{Backend, RUNTIME_DOCKER};
use wittyplay_docker::{CONTAINER_APP_RUN, CONTAINER_BIOS, Fake, LABEL_MANAGED, LABEL_SESSION};
#[cfg(unix)]
use wittyplay_emulators::Own;
use wittyplay_emulators::{FetchRequest, FetchResponse};

const TEST_IMAGE: &str = "ghcr.io/wittywilla/wittyplay-emu-test:1@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct Rig {
    _data: tempfile::TempDir,
    _server: tempfile::TempDir,
    app: Arc<crate::app::App>,
    fake: Arc<Fake>,
    docker: Arc<Docker>,
    dir: PathBuf,
    host: witty::host::HostClient,
    live: crate::play::testkit::LiveHost,
    /// Leaves the BIOS folder as the test made it.
    no_bios: bool,
}

fn who(id: i64, admin: bool) -> Who {
    Who { id, admin, profile: if admin { "adult".into() } else { String::new() }, ..Default::default() }
}

async fn rig_with(items: Vec<witty::host::Item>) -> Rig {
    let (data, server, app, host, live) = setup(items).await;
    let app = Arc::new(app);
    // The game runner is only asked for when a game starts; these tests start no libretro game.
    app.play.manager.configure(|c| c.runner = "a-runner-that-is-never-run".into());
    let docker = app.play.docker(&app).unwrap();
    let fake = Arc::new(Fake::new());
    let f = fake.clone();
    docker.set_connect(Arc::new(move || Ok(f.clone() as Arc<dyn Runtime>)));
    // These tests are of the container backend, whatever this machine would start with.
    lock(&docker.st).settings.runtime = RUNTIME_DOCKER.into();
    let dir = data.path().to_path_buf();
    Rig { _data: data, _server: server, app, fake, docker, dir, host, live, no_bios: false }
}

async fn rig() -> Rig {
    rig_with(vec![]).await
}

impl Rig {
    async fn put(&self, user: &Who, body: &str) -> crate::web::Done {
        do_put_settings(&self.app, user, body.as_bytes()).await
    }

    async fn enable(&self, extra: &str) {
        let body = if extra.contains("docker.runtime") {
            format!(r#"{{"docker.enabled":true,"docker.publishLoopback":true{extra}}}"#)
        } else {
            format!(r#"{{"docker.enabled":true,"docker.runtime":"docker","docker.publishLoopback":true{extra}}}"#)
        };
        self.put(&who(1, true), &body).await.unwrap_or_else(|e| panic!("enabling: {e:?}"));
    }

    /// Records an emulator as installed, as the installer would, without downloading it.
    fn install_record(&self, id: &str, entry: &str, extra: &[(&str, serde_json::Value)]) {
        let d = self.dir.join("emulators").join(id).join("1");
        std::fs::create_dir_all(&d).unwrap();
        let mut rec = json!({"id": id, "version": "1", "dir": d, "entry": entry, "sha256": "0".repeat(64), "source": "", "installedAt": 0});
        for (k, v) in extra {
            rec[*k] = v.clone();
        }
        let st = json!({ id: rec });
        std::fs::write(self.dir.join("emulators").join("installed.json"), serde_json::to_vec(&st).unwrap()).unwrap();
    }

    fn rom(&self) -> PathBuf {
        let p = self.dir.join("game.iso");
        std::fs::write(&p, b"x").unwrap();
        p
    }

    fn bios_dir(&self) -> PathBuf {
        self.dir.join("bios")
    }

    /// Starts a game the way the server does.
    async fn launch(&self, user: i64, item: i64, console: &str, emu: &str, rom: &Path) -> Result<Arc<launch::Session>, LaunchError> {
        if !self.no_bios {
            // Firmware "of the person's own", so an emulator that needs some starts.
            std::fs::create_dir_all(self.bios_dir()).unwrap();
            for n in ["ps2-0230e.bin", "keys.txt"] {
                std::fs::write(self.bios_dir().join(n), b"x").unwrap();
            }
        }
        self.docker
            .launch(LaunchOptions {
                user_id: user,
                item_id: item,
                title: "A game".into(),
                console: console.into(),
                rom: rom.to_path_buf(),
                emulator: emu.into(),
                system_dir: self.bios_dir().to_string_lossy().into_owned(),
            })
            .await
    }
}

fn refusal(r: &Result<Arc<launch::Session>, LaunchError>) -> String {
    match r {
        Err(LaunchError::Refused(no)) => no.code.clone(),
        _ => String::new(),
    }
}

fn fail(r: crate::web::Done) -> (u16, String, String) {
    let f = r.unwrap_err();
    (f.status, f.code.to_string(), f.message)
}

/// Every administrator's route refuses someone who isn't one, and changes nothing (Go's
/// TestDockerRoutesAreAdminOnly; signing in is the SDK's, and `Who::of` answers 401 for nobody).
#[tokio::test]
async fn routes_are_admin_only() {
    let r = rig().await;
    let me = who(2, false);
    let a = &r.app;
    let calls: Vec<(&str, crate::web::Done)> = vec![
        ("status", do_status(a, &me).await),
        ("diagnostics", do_diagnostics(a, &me).await),
        ("get settings", do_get_settings(a, &me)),
        ("put settings", r.put(&me, r#"{"docker.enabled":true}"#).await),
        ("emulators", do_list_emulators(a, &me).await),
        ("installed", do_list_installed(a, &me)),
        ("install", do_install(a, &me, "pcsx2", br#"{"license":"GPL-3.0-or-later"}"#).await),
        ("get install", do_get_install(a, &me, "pcsx2")),
        ("cancel install", do_cancel_install(a, &me, "pcsx2")),
        ("uninstall", do_uninstall(a, &me, "pcsx2")),
        ("manual", do_get_manual(a, &me, "ryujinx")),
        ("add manual", do_add_manual(a, &me, "ryujinx", b"{}")),
        ("own", do_get_own(a, &me)),
        ("put own", do_put_own(a, &me, b"[]")),
    ];
    for (name, got) in calls {
        let (status, code, _) = fail(got);
        assert!((status, code.as_str()) == (403, "admin-only"), "{name}: {status} {code}");
    }
    assert!(!r.docker.settings().enabled, "a refused request changed the settings");
}

/// Off by default: nothing is offered, a start is refused, and nothing reaches Docker (Go's
/// TestDockerDisabledByDefault).
#[tokio::test]
async fn disabled_by_default() {
    let r = rig().await;
    assert!(!r.docker.settings().enabled, "standalone emulators are on by default");
    let (s, v) = do_status(&r.app, &who(1, true)).await.unwrap();
    assert!(s == 200 && v["enabled"] == false && v["available"] == false, "status while off: {v}");
    assert_eq!(fail(do_install(&r.app, &who(1, true), "pcsx2", br#"{"license":"GPL-3.0-or-later"}"#).await).0, 409, "install while off");
    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    assert!(r.docker.offers("ps2", "").await.is_empty(), "offers while off");
    assert_eq!(refusal(&r.launch(1, 7, "ps2", "pcsx2", &r.rom()).await), "off");
    assert!(r.fake.specs().is_empty(), "Docker was used while off");
    // So does a startup sweep.
    r.fake.add(BTreeMap::from([(LABEL_MANAGED.to_string(), "true".to_string()), (LABEL_SESSION.to_string(), "old".to_string())]), true);
    r.docker.startup().await;
    assert_eq!(r.fake.live(), 1, "the startup sweep ran while off");
    // The schema says what's there, and that it's off.
    let (_, v) = do_get_settings(&r.app, &who(1, true)).unwrap();
    assert!(v["settings"]["docker.enabled"] == false && v["schema"].as_array().is_some_and(|s| !s.is_empty()), "settings: {v}");
}

/// Docker down is told in words, never an error (Go's TestDockerUnavailableIsGraceful).
#[tokio::test]
async fn unavailable_is_graceful() {
    let r = rig().await;
    r.fake.set_down(true);
    r.enable(&format!(r#","docker.images":{{"pcsx2":"{TEST_IMAGE}"}}"#)).await;
    let (s, v) = do_status(&r.app, &who(1, true)).await.unwrap();
    assert!(s == 200 && v["available"] == false && v["enabled"] == true, "status with Docker down: {v}");
    // Startup never fails.
    r.docker.startup().await;
    // A start is refused in a sentence, and the game's page says why the button is off.
    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    assert_eq!(refusal(&r.launch(1, 7, "ps2", "pcsx2", &r.rom()).await), "unavailable");
    let o = r.docker.offers("ps2", "").await;
    assert!(o.len() == 1 && !o[0].ready && o[0].why.contains("Docker"), "offers with Docker down: {o:?}");
    // Diagnostics say so too, and never fail.
    let (s, v) = do_diagnostics(&r.app, &who(1, true)).await.unwrap();
    assert!(s == 200 && v.to_string().contains(r#""state":"fail""#), "diagnostics with Docker down: {v}");
    // No connection at all is the same.
    let none = Docker::new(Make {
        data_dir: Some(tempfile::tempdir().unwrap().keep()),
        mgr: r.app.play.manager.clone(),
        fetcher: Arc::new(wittyplay_emulators::install::NoFetch),
    });
    lock(&none.st).settings.enabled = true;
    lock(&none.st).settings.runtime = RUNTIME_DOCKER.into();
    none.startup().await;
    let v = none.status().await;
    assert!(v["available"] == false, "status with no Docker: {v}");
}

/// With emulators set to run on this machine's desktop, diagnostics are about that: Docker isn't looked for or
/// mentioned, however absent it is, the graphics card is the machine's own, and no container image is asked for. A
/// desktop that can't be used says why, as its own check (Go TestDiagnosticsOnThisMachinesDesktop; the desktop here
/// is this machine's own, so whether it answers depends on the machine, and either answer must be in plain words).
#[tokio::test]
async fn diagnostics_on_this_machines_desktop() {
    let r = rig().await;
    r.fake.set_down(true);
    {
        let mut st = lock(&r.docker.st);
        st.settings.enabled = true;
        st.settings.runtime = wittyplay_docker::RUNTIME_HOST.into();
    }
    let (_, checks) = r.docker.diagnostics().await;
    let by: BTreeMap<&str, &status::Check> = checks.iter().map(|c| (c.id.as_str(), c)).collect();
    for c in &checks {
        assert!(!c.label.contains("Docker") && !c.detail.contains("Docker"), "check {}: {} {:?} {:?}", c.id, c.state, c.label, c.detail);
    }
    let runtime = by.get("runtime").expect("a runtime check");
    assert!(runtime.label.contains("desktop"), "runtime: {runtime:?}");
    assert!(runtime.state == "ok" || (runtime.state == "fail" && !runtime.detail.is_empty()), "runtime: {runtime:?}");
    assert_eq!(by.get("gpu").map(|c| c.state.as_str()), Some("ok"), "graphics card: {:?}", by.get("gpu"));
    assert!(!by.contains_key("images"), "a container image was asked for");
}

/// What an administrator may set is checked, kept, and read back (Go's TestDockerSettingsAreChecked).
#[tokio::test]
async fn settings_are_checked() {
    let r = rig().await;
    let admin = who(1, true);
    for bad in [
        r#"{"docker.enabled":true,"docker.network":"host"}"#,
        r#"{"docker.maxContainers":99}"#,
        r#"{"docker.backend":{"pcsx2":"root"}}"#,
        r#"{"docker.backend":{"pcsx2":"local+webrtc"}}"#,
        r#"{"docker.images":{"pcsx2":"ghcr.io/x/y:latest"}}"#,
        r#"{"docker.runtime":"chroot"}"#,
        r#"{"docker.unknown":1}"#,
        "not json",
    ] {
        assert_eq!(fail(r.put(&admin, bad).await).0, 400, "{bad}");
    }
    r.enable(r#","docker.maxContainers":3"#).await;
    // They're kept, and a new process reads them back.
    let again = Docker::new(Make {
        data_dir: Some(r.dir.clone()),
        mgr: r.app.play.manager.clone(),
        fetcher: Arc::new(wittyplay_emulators::install::NoFetch),
    });
    let s = again.settings();
    assert!(s.enabled && s.max_containers == 3, "settings weren't kept: {s:?}");
    // The schema is data a page can draw: every field says who may set it, and maps say their keys.
    let (_, v) = do_get_settings(&r.app, &admin).unwrap();
    let schema = v["schema"].as_array().unwrap();
    assert!(!schema.is_empty());
    for f in schema {
        let (kind, scope) = (f["kind"].as_str().unwrap_or(""), f["scope"].as_str().unwrap_or(""));
        let map_bad = kind == "map" && (f["mapOf"].as_str().unwrap_or("").is_empty() || f["mapKeys"].as_array().is_none_or(Vec::is_empty));
        let choice_bad = kind == "choice" && f["choices"].as_array().is_none_or(Vec::is_empty);
        assert!(
            scope == "admin" && !f["label"].as_str().unwrap_or("").is_empty() && !map_bad && !choice_bad,
            "a field a page couldn't draw: {f}"
        );
    }
}

/// A start finds what an earlier run left behind and removes only WittyPlay's (Go's TestDockerStartupSweep).
#[tokio::test]
async fn startup_sweep() {
    let r = rig().await;
    lock(&r.docker.st).settings.enabled = true;
    r.fake.add(BTreeMap::from([(LABEL_MANAGED.to_string(), "true".to_string()), (LABEL_SESSION.to_string(), "old".to_string())]), true);
    r.fake.add(BTreeMap::from([("someone.else".to_string(), "true".to_string())]), true);
    r.docker.startup().await;
    assert_eq!(r.fake.live(), 1, "after the sweep, only what isn't WittyPlay's is left");
}

/// Starting, rejoining, listing, pausing and stopping, for a desktop and for a stream (Go's TestDockerSessionLaunch;
/// the desktop's own page isn't a route of the module, see the port notes).
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn session_launch() {
    let r = rig().await;
    r.enable(&format!(
        r#","docker.maxContainers":4,"docker.memoryMB":8192,"docker.images":{{"cemu":"{TEST_IMAGE}","pcsx2":"{TEST_IMAGE}"}}"#
    ))
    .await;
    let rom = r.rom();
    // An emulator that doesn't play the console, one that isn't installed, one that isn't listed.
    assert_eq!(refusal(&r.launch(5, 1, "snes", "pcsx2", &rom).await), "wrong-console");
    assert_eq!(refusal(&r.launch(5, 1, "dc", "flycast", &rom).await), "not-installed");
    assert_eq!(refusal(&r.launch(5, 1, "ps2", "nope", &rom).await), "no-emulator");
    assert!(r.fake.specs().is_empty(), "a refused start reached Docker");

    // Cemu streams through KasmVNC.
    r.install_record("cemu", "Cemu-2.6-x86_64.AppImage", &[]);
    let ds = r.launch(5, 1, "wiiu", "cemu", &rom).await.unwrap();
    let kasm = lock(&ds.kasm_url).clone();
    assert!(
        ds.backend == Backend::DockerKasmVNC
            && kasm.starts_with(&format!("/kasm/{}/", ds.id))
            && kasm.len() == format!("/kasm/{}/", ds.id).len() + 65,
        "session: {} {kasm}",
        ds.id
    );
    let spec = r.fake.specs().last().cloned().unwrap();
    assert!(spec.tmpfs.contains_key(CONTAINER_APP_RUN), "an AppImage got no {CONTAINER_APP_RUN}");
    wittyplay_docker::check(&spec).unwrap();
    let b = ds.to_json().to_string();
    for want in [
        r#""kasmUrl""#.to_string(),
        r#""backend":"docker+kasmvnc""#.into(),
        format!(r#""stop":"/docker/sessions/{}""#, ds.id),
        r#""players":1"#.into(),
        r#""notices":["#.into(),
    ] {
        assert!(b.contains(&want), "start's answer lacks {want}: {b}");
    }
    // Opening the same game again is the same session, not a second emulator.
    let again = r.launch(5, 1, "wiiu", "cemu", &rom).await.unwrap();
    assert!(again.id == ds.id && r.fake.specs().len() == 1, "rejoining made {} specs", r.fake.specs().len());
    // The desktop is reached by the ticket in its address and nothing else.
    let ticket = kasm.trim_end_matches('/').rsplit('/').next().unwrap().to_string();
    assert!(r.docker.proxy.upstream(&ds.id, &ticket).is_some(), "the desktop with its ticket");
    assert!(
        r.docker.proxy.upstream(&ds.id, &"0".repeat(64)).is_none() && r.docker.proxy.upstream(&ds.id, "").is_none(),
        "the desktop without its ticket"
    );
    // Uninstalling an emulator in use is refused, and so is turning the backend off under a game.
    assert_eq!(fail(do_uninstall(&r.app, &who(1, true), "cemu")).0, 409);
    assert_eq!(fail(r.put(&who(1, true), r#"{"docker.enabled":false}"#).await).0, 409, "turning off under a game");
    // The list: the player and an administrator see it, anyone else sees nothing.
    let l = do_list_sessions(&r.app, &who(5, false)).unwrap().1.to_string();
    assert!(l.contains(&ds.id) && l.contains(r#""mine":true"#), "the player's list: {l}");
    let l = do_list_sessions(&r.app, &who(1, true)).unwrap().1.to_string();
    assert!(l.contains(&ds.id) && l.contains(r#""mine":false"#), "an administrator's list: {l}");
    assert_eq!(do_list_sessions(&r.app, &who(6, false)).unwrap().1, json!([]), "someone else's list");
    // Pause and resume are the player's; someone else gets "no such game", an admin included.
    assert_eq!(fail(do_pause(&r.app, &who(6, true), &ds.id, true).await).0, 404);
    assert_eq!(do_pause(&r.app, &who(5, false), &ds.id, true).await.unwrap().0, 204);
    assert!(do_list_sessions(&r.app, &who(5, false)).unwrap().1.to_string().contains(r#""state":"paused""#), "a paused game's state");
    assert_eq!(do_pause(&r.app, &who(5, false), &ds.id, false).await.unwrap().0, 204);
    // Someone else can't stop it; an administrator can.
    assert_eq!(fail(do_stop_session(&r.app, &who(6, false), &ds.id).await).0, 404);
    assert_eq!(do_stop_session(&r.app, &who(1, true), &ds.id).await.unwrap().0, 204);
    ds.done().await;
    assert_eq!(r.fake.live(), 0, "containers left after stopping");

    // PCSX2 streams through the relay into WebRTC.
    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    let ds = r.launch(5, 2, "ps2", "pcsx2", &rom).await.unwrap();
    assert!(ds.backend == Backend::DockerWebRTC && ds.relay().is_some() && ds.players == 4 && ds.width == 1280, "session {}", ds.id);
    assert!(ds.to_json().to_string().contains(&format!(r#""connect":"/docker/sessions/{}/connect""#, ds.id)), "start's answer");
    assert_eq!(fail(do_connect(&r.app, &who(6, false), &ds.id, b"{}").await).0, 404, "someone else connecting");
    assert_eq!(fail(do_connect(&r.app, &who(1, true), &ds.id, b"{}").await).0, 404, "an administrator connecting to someone's game");
    assert!(fail(do_connect(&r.app, &who(5, false), &ds.id, br#"{"hello":{"v":1}}"#).await).0 >= 400, "a bad hello was accepted");
    // One game at a time for each person: another game ends this one. Someone else's is untouched.
    let other = r.launch(6, 2, "ps2", "pcsx2", &rom).await.unwrap();
    let next = r.launch(5, 3, "ps2", "pcsx2", &rom).await.unwrap();
    ds.done().await;
    assert!(
        ds.c.reason() == "replaced" && r.fake.live() == 2 && r.docker.session(&other.id).is_some() && r.docker.session(&next.id).is_some(),
        "after starting another: reason {:?}, {} live",
        ds.c.reason(),
        r.fake.live()
    );
    // An administrator's "not offered" refuses it.
    r.docker.stop_all().await;
    next.done().await;
    other.done().await;
    wait_for(|| r.docker.count() == 0).await;
    r.enable(&format!(r#","docker.backend":{{"pcsx2":"process"}},"docker.images":{{"pcsx2":"{TEST_IMAGE}"}}"#)).await;
    assert_eq!(refusal(&r.launch(5, 2, "ps2", "pcsx2", &rom).await), "turned-off");
    assert!(r.docker.offers("ps2", "").await.is_empty(), "an emulator set to process is offered");
}

/// A small machine is told plainly what it can't run, before anything is started (Go's
/// TestDockerRefusesSmallMachines).
#[tokio::test]
async fn refuses_small_machines() {
    let r = rig().await;
    r.fake.set_machine(Status { arch: "arm64".into(), cpus: 4, memory_mb: 906, ..Default::default() });
    r.enable(&format!(r#","docker.images":{{"ppsspp":"{TEST_IMAGE}","pcsx2":"{TEST_IMAGE}"}}"#)).await;
    r.install_record("ppsspp", "PPSSPP.AppImage", &[]);
    let got = r.launch(5, 1, "psp", "ppsspp", &r.rom()).await;
    match &got {
        Err(LaunchError::Refused(no)) if no.code == "too-small" && no.text.contains("memory") && no.text.contains("PPSSPP") => {}
        _ => panic!("a start on a small machine: {:?}", got.as_ref().err()),
    }
    assert!(r.fake.specs().is_empty(), "something was started on a machine too small for it");
    let o = r.docker.offers("psp", "").await;
    assert!(o.len() == 1 && !o[0].ready && o[0].why.contains("memory"), "offers on a small machine: {o:?}");
    let (_, v) = do_list_emulators(&r.app, &who(1, true)).await.unwrap();
    for c in v.as_array().unwrap() {
        match c["id"].as_str().unwrap() {
            "ppsspp" => assert!(
                c["runnable"] == false && c["whyNot"].as_str().unwrap().contains("memory") && c["installable"] == true,
                "ppsspp on a small arm64 machine: {c}"
            ),
            // Its only download is for x86-64: the machine containers run on decides, not this one.
            "pcsx2" => assert!(c["installable"] == false && c["why"].as_str().unwrap().contains("linux/arm64"), "pcsx2 on arm64: {c}"),
            _ => {}
        }
    }
    assert!(
        do_diagnostics(&r.app, &who(1, true)).await.unwrap().1.to_string().contains("too little memory"),
        "diagnostics on a small machine"
    );
    // A middling machine: the memory limit never promises more than there is.
    let r2 = rig().await;
    r2.fake.set_machine(Status { arch: "amd64".into(), cpus: 4, memory_mb: 3000, ..Default::default() });
    r2.enable(&format!(r#","docker.images":{{"flycast":"{TEST_IMAGE}"}}"#)).await;
    r2.install_record("flycast", "flycast-x86_64.AppImage", &[]);
    r2.launch(5, 1, "dc", "flycast", &r2.rom()).await.unwrap();
    assert!(r2.fake.specs()[0].memory_bytes >> 20 <= 3000, "a container was promised more than the machine has");
}

/// An install nobody checked is never run (Go's TestDockerUnverifiedInstallIsNotRun).
#[tokio::test]
async fn unverified_install_is_not_run() {
    let r = rig().await;
    r.enable(&format!(r#","docker.images":{{"pcsx2":"{TEST_IMAGE}"}}"#)).await;
    r.install_record("pcsx2", "pcsx2.AppImage", &[("unverified", json!(true))]);
    assert_eq!(refusal(&r.launch(5, 1, "ps2", "pcsx2", &r.rom()).await), "unverified");
}

/// With the runtime set to local a game goes to the sandbox without Docker: no image, no network, and a socket for
/// the picture and the input (Go's TestDockerLocalSandbox).
#[cfg(unix)]
#[tokio::test]
async fn local_sandbox() {
    let r = rig().await;
    let local = Arc::new(Fake::new());
    r.docker.set_local(local.clone(), Arc::new(Vec::new));
    r.enable(r#","docker.runtime":"local","docker.memoryMB":8192"#).await;
    r.install_record("cemu", "Cemu-2.6-x86_64.AppImage", &[]);
    let ds = r.launch(5, 1, "wiiu", "cemu", &r.rom()).await.unwrap();
    assert!(
        r.fake.specs().is_empty() && local.specs().len() == 1,
        "docker got {} specs and the local sandbox {}",
        r.fake.specs().len(),
        local.specs().len()
    );
    let spec = local.specs()[0].clone();
    // Cemu's own stream is the desktop, which the local sandbox doesn't have: it's streamed.
    assert!(
        ds.backend == Backend::LocalWebRTC
            && ds.relay().is_some()
            && spec.local
            && spec.image.is_empty()
            && spec.network == wittyplay_docker::LOCAL_NETWORK
            && spec.publish.is_empty(),
        "session {}, spec {spec:?}",
        ds.id
    );
    wittyplay_docker::check(&spec).unwrap();
    let io = lock(&r.docker.st).sessions.get(&ds.id).map(|_| ());
    assert!(io.is_some());
    assert_eq!(do_stop_session(&r.app, &who(5, false), &ds.id).await.unwrap().0, 204);
    ds.done().await;
    // A machine without it says what's missing instead.
    r.docker.set_local(local, Arc::new(|| vec!["bubblewrap (the bwrap program) isn't installed".to_string()]));
    let (_, v) = do_status(&r.app, &who(1, true)).await.unwrap();
    assert!(v.to_string().contains("bubblewrap") && v["runtime"] == "local", "status: {v}");
}

/// The list names each emulator with its licence and where it came from, tells what's installed, and an install
/// must name the licence it was shown (Go's TestDockerCatalogAndInstalled).
#[tokio::test]
async fn catalog_and_installed() {
    let r = rig().await;
    let admin = who(1, true);
    let (_, v) = do_list_emulators(&r.app, &admin).await.unwrap();
    let list = v.as_array().unwrap();
    assert!(list.len() >= 9, "catalog: {} emulators", list.len());
    for c in list {
        if c["id"] == "duckstation" {
            assert!(c["installable"] == false, "a non-commercial emulator is offered for download");
        }
        assert!(
            ["license", "licenseUrl", "upstream"].iter().all(|k| !c[*k].as_str().unwrap_or("").is_empty()),
            "{}: a page couldn't show its licence",
            c["id"]
        );
    }
    assert!(!v.to_string().contains(r.dir.to_str().unwrap()), "the list tells a browser where things are on this machine's disk");
    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    let (_, v) = do_list_installed(&r.app, &admin).unwrap();
    assert!(v.to_string().contains(r#""pcsx2""#) && !v.to_string().contains(r.dir.to_str().unwrap()), "installed: {v}");
    // What's installed is version "1"; the list has a newer one.
    let (_, v) = do_list_emulators(&r.app, &admin).await.unwrap();
    let c = v.as_array().unwrap().iter().find(|c| c["id"] == "pcsx2").unwrap();
    assert!(!c["installed"].is_null() && c["updateAvailable"] == true, "pcsx2: {c}");
    r.enable("").await;
    // The licence has to have been shown: an install that doesn't name it is refused.
    for body in ["", "{}", r#"{"license":"MIT"}"#] {
        let (s, code, _) = fail(do_install(&r.app, &admin, "pcsx2", body.as_bytes()).await);
        assert!(s == 400 && code == "license", "install with body {body:?}: {s} {code}");
    }
    assert_eq!(fail(do_install(&r.app, &admin, "nope", b"{}").await).0, 404, "installing what isn't listed");
    assert_eq!(fail(do_get_install(&r.app, &admin, "pcsx2")).0, 404, "a job that never started");
    assert_eq!(fail(do_cancel_install(&r.app, &admin, "pcsx2")).0, 404, "cancelling a job that never started");
    assert_eq!(do_uninstall(&r.app, &admin, "pcsx2").unwrap().0, 204, "uninstall");
}

/// A fetcher that waits to be let go, then fails (Go's test refused the download in its HTTP client).
struct Held(Mutex<mpsc::Receiver<()>>);

impl Fetcher for Held {
    fn get(&self, _: &FetchRequest) -> wittyplay_emulators::Result<FetchResponse> {
        let _ = lock(&self.0).recv_timeout(Duration::from_secs(20));
        Err(wittyplay_emulators::Error::msg("no network in tests"))
    }
}

async fn wait_job(r: &Rig, id: &str, state: &str) -> Job {
    for _ in 0..400 {
        if let Some(j) = r.docker.job(id).filter(|j| j.state == state) {
            return j;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the job is {:?}, not {state:?}", r.docker.job(id).map(|j| j.state));
}

/// An install runs in the background, says how far it has got, can be cancelled, and a failed one says why (Go's
/// TestDockerInstallJob). The download is refused by the fetcher, so nothing leaves the machine.
#[tokio::test]
async fn install_job() {
    let r = rig().await;
    r.enable("").await;
    let admin = who(1, true);
    let (release, rx) = mpsc::channel();
    r.docker.set_fetcher(Arc::new(Held(Mutex::new(rx))));
    let body = br#"{"license":"GPL-2.0-only"}"#;
    let (s, v) = do_install(&r.app, &admin, "flycast", body).await.unwrap();
    assert!(s == 202 && v["state"] == "running", "install: {s} {v}");
    assert_eq!(fail(do_install(&r.app, &admin, "flycast", body).await).0, 409, "installing twice at once");
    let (_, v) = do_list_emulators(&r.app, &admin).await.unwrap();
    assert!(v.to_string().contains(r#""job":{"id":"flycast","state":"running""#), "the list doesn't show the job: {v}");
    assert_eq!(do_cancel_install(&r.app, &admin, "flycast").unwrap().0, 204);
    release.send(()).unwrap();
    wait_job(&r, "flycast", "cancelled").await;
    // Again, and this time the download fails.
    let (s, _) = do_install(&r.app, &admin, "flycast", body).await.unwrap();
    assert_eq!(s, 202, "install again");
    release.send(()).unwrap();
    let j = wait_job(&r, "flycast", "failed").await;
    assert!(j.error.contains("no network in tests"), "a failed job's reason: {:?}", j.error);
}

/// The form is data, values are checked against it, each layer belongs to who it should, and what's set reaches the
/// emulator's own files and the container (Go's TestEmulatorSettings).
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn emulator_settings() {
    let r = rig().await;
    r.enable(&format!(r#","docker.images":{{"pcsx2":"{TEST_IMAGE}"}}"#)).await;
    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    let get = |u: &Who, q: Option<&str>| do_get_emulator_settings(&r.app, u, "pcsx2", q).unwrap().1;
    let got = get(&who(5, false), None);
    let keys: Vec<&str> = got["schema"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
    for s in got["schema"].as_array().unwrap() {
        let scope = s["scope"].as_str().unwrap_or("");
        assert!(
            !s["label"].as_str().unwrap_or("").is_empty() && (scope == "admin" || scope == "user"),
            "a setting a page couldn't draw: {s}"
        );
        assert!(s["fixed"].is_null(), "a fixed setting is offered: {s}");
    }
    for k in ["stream.size", "stream.kbps", "keys.p1", "keys.p4", "renderer", "scale"] {
        assert!(keys.contains(&k), "the schema lacks {k}");
    }
    assert!(got["canAdmin"] == false && got["effective"]["renderer"] == "opengl" && got["effective"]["scale"] == "1", "defaults: {got}");
    let put = |u: &Who, body: &str| do_put_emulator_settings(&r.app, u, "pcsx2", body.as_bytes());
    // Refusals: the wrong scope for who's asking, an admin-only setting, values the schema doesn't have.
    for (body, want) in [
        (r#"{"scope":"admin","values":{"renderer":"vulkan"}}"#, 403),
        (r#"{"scope":"user","values":{"renderer":"vulkan"}}"#, 403),
        (r#"{"scope":"game","game":9,"values":{"keys.p1":{}}}"#, 403),
        (r#"{"scope":"user","values":{"scale":"9"}}"#, 400),
        (r#"{"scope":"user","values":{"scale":2}}"#, 400),
        (r#"{"scope":"user","values":{"nope":"x"}}"#, 400),
        (r#"{"scope":"user","values":{"biosFolder":"/etc"}}"#, 400),
        (r#"{"scope":"user","values":{"stream.kbps":99999}}"#, 400),
        (r#"{"scope":"game","values":{"scale":"2"}}"#, 400),
        (r#"{"scope":"everyone","values":{}}"#, 400),
        (r#"{"scope":"user","values":{"scale":"2"},"extra":1}"#, 400),
    ] {
        assert_eq!(fail(put(&who(5, false), body)).0, want, "{body}");
    }
    // A key that isn't a key's name never reaches the sandbox's command line.
    assert_eq!(
        fail(put(&who(1, true), r#"{"scope":"admin","values":{"keys.p1":{"a":"x; rm -rf /"}}}"#)).0,
        400,
        "a key with a command in it"
    );
    // An administrator sets everyone's; a person sets their own; a game has its own.
    put(&who(1, true), r#"{"scope":"admin","values":{"renderer":"vulkan","scale":"2","stream.size":"1920x1080","keys.p1":{"a":"c"}}}"#)
        .unwrap();
    put(&who(5, false), r#"{"scope":"user","values":{"scale":"3","stream.kbps":3000}}"#).unwrap();
    let got = put(&who(5, false), r#"{"scope":"game","game":42,"values":{"scale":"4","widescreen":true}}"#).unwrap().1;
    assert!(
        got["effective"]["scale"] == "4"
            && got["effective"]["renderer"] == "vulkan"
            && got["game"]["scale"] == "4"
            && got["user"]["scale"] == "3"
            && got["admin"]["scale"] == "2",
        "layers: {got}"
    );
    assert_eq!(get(&who(5, false), None)["effective"]["scale"], "3", "without the game");
    let other = get(&who(6, false), Some("42"));
    assert!(
        other["effective"]["scale"] == "2" && other["user"] == json!({}) && other["game"] == json!({}),
        "someone else sees this person's settings: {other}"
    );
    // They're kept: a new process reads them back.
    let again = Docker::new(Make {
        data_dir: Some(r.dir.clone()),
        mgr: r.app.play.manager.clone(),
        fetcher: Arc::new(wittyplay_emulators::install::NoFetch),
    });
    let (a, u, g) = again.store.layers("pcsx2", 5, 42);
    assert!(a["scale"] == "2" && u["scale"] == "3" && g["scale"] == "4", "settings weren't kept");
    // And a start uses them: the emulator's own file, the stream's size, the keys.
    let ds = r.launch(5, 42, "ps2", "pcsx2", &r.rom()).await.unwrap();
    let ini = std::fs::read_to_string(r.dir.join("docker/saves/5/pcsx2/config/PCSX2/inis/PCSX2.ini")).unwrap();
    for want in ["[EmuCore/GS]", "Renderer = 14", "upscale_multiplier = 4", "AspectRatio = 16:9", "[Folders]", "Bios = /bios"] {
        assert!(ini.contains(want), "PCSX2.ini lacks {want:?}:\n{ini}");
    }
    let env = r.fake.specs()[0].env.join("\n");
    for want in ["WITTYPLAY_WIDTH=1920", "WITTYPLAY_HEIGHT=1080", "WITTYPLAY_KBPS=3000", r#"WITTYPLAY_KEYS=[{"a":"c"}"#] {
        assert!(env.contains(want), "the container's environment lacks {want}:\n{env}");
    }
    assert_eq!((ds.width, ds.height), (1920, 1080), "the session's size");
    // Clearing a value goes back to the layer below.
    let got = put(&who(5, false), r#"{"scope":"game","game":42,"values":{"scale":null}}"#).unwrap().1;
    assert_eq!(got["effective"]["scale"], "3", "after clearing");
}

/// The firmware an emulator wants is said to be there or not only once the server has said where the folder is; an
/// emulator that needs it won't start without it (Go's TestBiosStatus).
#[tokio::test]
async fn bios_status() {
    let mut r = rig().await;
    r.no_bios = true;
    r.enable(&format!(r#","docker.images":{{"pcsx2":"{TEST_IMAGE}"}}"#)).await;
    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    let bios = r.bios_dir();
    std::fs::create_dir_all(&bios).unwrap();
    let bios_text = bios.to_string_lossy().into_owned();
    let admin = who(1, true);
    // Before the server has said where the BIOS folder is, nothing is claimed either way.
    r.docker.note_system_dir("");
    lock(&r.docker.st).system_dir.clear();
    let e = wittyplay_emulators::find("pcsx2").unwrap();
    assert!(r.docker.bios_status(&e).is_empty(), "BIOS status without a folder");
    let o = r.docker.offers("ps2", &bios_text).await;
    assert!(o.len() == 1 && !o[0].ready && o[0].why.contains("firmware"), "offers without a BIOS: {o:?}");
    assert_eq!(refusal(&r.launch(5, 1, "ps2", "pcsx2", &r.rom()).await), "needs-bios");
    std::fs::write(bios.join("PS2-0230e-20080220.bin"), b"x").unwrap();
    let o = r.docker.offers("ps2", &bios_text).await;
    assert!(o.len() == 1 && o[0].ready, "offers with a BIOS: {o:?}");
    // The list says the same.
    let (_, v) = do_list_emulators(&r.app, &admin).await.unwrap();
    assert!(v.to_string().contains(r#"{"name":"ps2-*.bin","present":true"#), "the list's BIOS status: {v}");
    r.launch(5, 1, "ps2", "pcsx2", &r.rom()).await.unwrap();
    // The folder is given read-only.
    let found = r.fake.specs()[0].mounts.iter().any(|m| m.target == CONTAINER_BIOS && m.read_only && Path::new(&m.source) == bios);
    assert!(found, "the BIOS folder's mount: {:?}", r.fake.specs()[0].mounts);
}

/// An emulator is offered on a game's page by the game's console id, so the list has to use WittyPlay's own ids (Go's
/// TestEmulatorsNameConsolesTheLibraryHas).
#[test]
fn emulators_name_consoles_the_library_has() {
    for e in &wittyplay_emulators::builtin().unwrap().emulators {
        for sys in &e.systems {
            assert!(wittyplay_core::consoles::by_id(sys).is_some(), "{} plays {sys:?}, which is no console the library has", e.id);
            assert!(
                e.plays(sys) && e.plays(&format!("custom-{sys}")) && !e.plays("custom-") && !e.plays(""),
                "{}: plays is wrong for {sys:?}",
                e.id
            );
        }
    }
    for c in ["gc", "dc", "ps1"] {
        assert!(!wittyplay_emulators::for_system(c).is_empty(), "an emulator isn't found by {c}");
    }
}

/// An emulator added by hand: found in its drop folder (a Linux build, as a container runs it), checked, added;
/// never installable; a program that isn't it is refused in words (Go's TestManualEmulatorRoutes).
#[cfg(unix)]
#[tokio::test]
async fn manual_emulator_routes() {
    use std::os::unix::fs::PermissionsExt;
    let r = rig().await;
    r.enable("").await;
    let admin = who(1, true);
    let drop = r.dir.join("manual").join("ryujinx");
    std::fs::create_dir_all(&drop).unwrap();
    let program = |p: &Path| {
        std::fs::write(p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    program(&drop.join("Ryujinx"));
    let (s, v) = do_get_manual(&r.app, &admin, "ryujinx").unwrap();
    assert!(s == 200 && v.to_string().contains(r#""detected""#) && v.to_string().contains("ryujinx.app"), "view: {v}");
    assert_eq!(
        fail(do_add_manual(&r.app, &who(5, false), "ryujinx", br#"{"program":""}"#)).0,
        403,
        "someone who isn't an administrator added it"
    );
    let other = r.dir.join("Other");
    program(&other);
    let (s, _, text) =
        fail(do_add_manual(&r.app, &admin, "ryujinx", format!(r#"{{"program":{}}}"#, json!(other.to_string_lossy())).as_bytes()));
    assert!(s == 400 && text.contains("isn't Ryujinx"), "another program: {s} {text}");
    let (s, v) = do_add_manual(&r.app, &admin, "ryujinx", br#"{"program":""}"#).unwrap();
    assert!(s == 200 && v.to_string().contains(r#""source":"manual""#), "adding it: {v}");
    assert!(fail(do_install(&r.app, &admin, "ryujinx", br#"{"license":"MIT"}"#).await).0 >= 400, "it could be downloaded");
    let (_, v) = do_list_emulators(&r.app, &admin).await.unwrap();
    let c = v.as_array().unwrap().iter().find(|c| c["id"] == "ryujinx").unwrap();
    assert!(c["installable"] == false && !c["manual"].is_null() && !c["installed"].is_null(), "in the list: {c}");
    // Its version couldn't be read, and there's nothing to update it to: no update offered.
    assert_eq!(c["updateAvailable"], false, "an update offered for a program added by hand");
    // Offered to its console with its own version, which this one doesn't say: not the list's.
    let o = r.docker.offers("switch", "").await;
    let o = o.iter().find(|o| o.id == "ryujinx").expect("not offered to the Switch once added");
    assert!(o.version.is_empty(), "offered as version {:?}", o.version);
    assert!(do_uninstall(&r.app, &admin, "ryujinx").is_ok(), "forgetting it");
    assert!(drop.join("Ryujinx").exists(), "forgetting it removed the program");
}

/// An administrator's own program: a real program file on this server, for consoles that exist, found by `find` and
/// `for_system` once set, and taking the settings of the emulator it's a build of (Go's TestOwnPrograms).
#[cfg(unix)]
#[tokio::test]
async fn own_programs() {
    use std::os::unix::fs::PermissionsExt;
    let r = rig().await;
    let dir = tempfile::tempdir().unwrap();
    let prog = dir.path().join("rpcs3");
    std::fs::write(&prog, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ok = |c: &str| c == "ps3" || c == "switch";
    let o = wittyplay_emulators::check_own(
        Own {
            name: "RPCS3 from packages".into(),
            systems: vec!["ps3".into()],
            program: prog.clone(),
            like: "rpcs3".into(),
            ..Default::default()
        },
        Some(&ok),
    )
    .unwrap();
    assert_eq!(o.id, "own-rpcs3-from-packages");
    let own = || Own { name: "x".into(), systems: vec!["ps3".into()], program: prog.clone(), ..Default::default() };
    for (name, bad) in [
        ("relative path", Own { name: "x".into(), systems: vec!["ps3".into()], program: "rpcs3".into(), ..Default::default() }),
        ("missing", Own { name: "x".into(), systems: vec!["ps3".into()], program: dir.path().join("nope"), ..Default::default() }),
        ("a folder", Own { name: "x".into(), systems: vec!["ps3".into()], program: dir.path().to_path_buf(), ..Default::default() }),
        ("no console", Own { name: "x".into(), program: prog.clone(), ..Default::default() }),
        ("wrong console", Own { name: "x".into(), systems: vec!["nes64".into()], program: prog.clone(), ..Default::default() }),
        ("line break", Own { args: vec!["a\nb".into()], ..own() }),
        ("settings out", Own { config_dir: "../../etc".into(), ..own() }),
        ("unknown like", Own { like: "nothing".into(), ..own() }),
    ] {
        assert!(wittyplay_emulators::check_own(bad, Some(&ok)).is_err(), "{name} was accepted");
    }
    let not_exec = dir.path().join("data");
    std::fs::write(&not_exec, b"").unwrap();
    assert!(
        wittyplay_emulators::check_own(
            Own { name: "x".into(), systems: vec!["ps3".into()], program: not_exec, ..Default::default() },
            Some(&ok)
        )
        .is_err(),
        "a file that can't run was accepted"
    );
    wittyplay_emulators::set_own(std::slice::from_ref(&o));
    let e = wittyplay_emulators::find(&o.id);
    wittyplay_emulators::set_own(&[]);
    let e = e.expect("find doesn't know it");
    assert!(e.own && e.base() == "rpcs3" && e.needs_bios && !e.args.is_empty(), "{e:?}");
    wittyplay_emulators::set_own(std::slice::from_ref(&o));
    assert!(wittyplay_emulators::for_system("ps3").iter().any(|x| x.id == o.id), "for_system doesn't list it");
    let i = r.docker.installed(&e).expect("installed");
    wittyplay_emulators::set_own(&[]);
    assert!(i.dir == dir.path() && i.entry == "rpcs3", "installed {i:?}");
}

/// A game in a standalone emulator is a host session like any game: the server is told, a refusal is the backend's
/// words, and the server ending the session stops the emulator (Go's TestPlayWithAnEmulator, on the fake Docker).
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn play_with_an_emulator() {
    let data_rom = tempfile::tempdir().unwrap();
    let rom = data_rom.path().join("Game.iso");
    std::fs::write(&rom, b"a disc").unwrap();
    let p = |p: &Path| p.to_string_lossy().into_owned();
    let r = rig_with(vec![
        game(7, "ps2", &p(&rom)),
        game(8, "ps2", &p(&data_rom.path().join("gone.iso"))),
        game(9, crate::play::game::RIG_CONSOLE, &p(&rom)),
    ])
    .await;
    let me = who(3, false);
    let req = Req::default();
    let play = |id: &str, body: serde_json::Value| {
        let (app, host, id) = (r.app.clone(), r.host.clone(), id.to_string());
        let me = me.clone();
        let req = req.clone();
        async move { do_play_game_emulator(&app, &host, &host, &me, &id, body.to_string().as_bytes(), &req).await }
    };
    assert_eq!(fail(play("7", json!({"emulator": "../x"})).await).0, 400, "a name that isn't an emulator's");
    assert_eq!(fail(play("9", json!({"emulator": "pcsx2"})).await).0, 404, "a rig's game");
    assert_eq!(fail(play("8", json!({"emulator": "pcsx2"})).await).0, 404, "a missing file");
    // Turned on, installed, with no firmware: the backend's own words, and the server's session let go.
    r.enable(&format!(r#","docker.maxContainers":1,"docker.images":{{"pcsx2":"{TEST_IMAGE}"}}"#)).await;
    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    std::fs::create_dir_all(r.bios_dir()).unwrap();
    let (s, v) = play("7", json!({"emulator": "pcsx2"})).await.unwrap();
    assert!(s == 409 && v["code"] == "needs-bios", "refused: {s} {v}");
    assert_eq!(r.live.0.ended.lock().unwrap().len(), 1, "the server's session for a refused start wasn't let go");
    // Busy: someone else holds the only place.
    std::fs::write(r.bios_dir().join("ps2-0230e.bin"), b"x").unwrap();
    let held = r.launch(6, 70, "ps2", "pcsx2", &rom).await.unwrap();
    let (s, v) = play("7", json!({"emulator": "pcsx2"})).await.unwrap();
    assert!(s == 503 && v["code"] == "busy", "busy: {s} {v}");
    assert_eq!(r.live.0.ended.lock().unwrap().len(), 2);
    r.docker.stop(&held.id).await.unwrap();
    held.done().await;

    let (s, v) = play("7", json!({"emulator": "pcsx2", "device": "Living room TV"})).await.unwrap();
    let id = v["id"].as_str().unwrap_or("").to_string();
    assert!(
        s == 201 && !id.is_empty() && v["stop"] == format!("{ROUTE_BASE}/docker/sessions/{id}") && v["notices"].is_array(),
        "started: {s} {v}"
    );
    assert!(v["connect"].as_str().is_some_and(|c| c.starts_with(ROUTE_BASE)), "connect: {v}");
    {
        let started = r.live.0.started.lock().unwrap();
        let last = started.last().unwrap();
        assert!(last.person == "3" && last.item.as_deref() == Some("7"), "host session: {last:?}");
    }
    assert!(r.app.play.live.has(&id), "the game isn't followed");
    // The server ends it: the emulator is stopped, and the session let go.
    let host_id = r.app.play.live.by_sid(&id).expect("its server session").host;
    crate::lifecycle::session_stopped(&r.app, &json!({"session": host_id, "reason": "signed-out"}));
    wait_for(|| r.docker.session(&id).is_none()).await;
    wait_for(|| r.live.0.ended.lock().unwrap().len() == 3).await;
    wait_for(|| !r.app.play.live.has(&id)).await;
    let _ = AtomicBool::new(false).load(Ordering::SeqCst);
}

/// An administrator's own save of the list of programs is kept, listed back and read by a new start; a list
/// past the size a save takes is refused, and so is anyone else's.
#[cfg(unix)]
#[tokio::test]
async fn an_administrator_saves_their_own_programs() {
    use std::os::unix::fs::PermissionsExt;
    let r = rig().await;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("myemu");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let admin = who(1, true);
    let list = json!([{"name": "My emulator", "systems": ["ps3"], "program": program}]).to_string();
    let (status, saved) = do_put_own(&r.app, &admin, list.as_bytes()).unwrap();
    assert_eq!((status, saved["own"][0]["id"].as_str()), (200, Some("own-my-emulator")), "{saved}");
    let (_, got) = do_get_own(&r.app, &admin).unwrap();
    assert_eq!(got["own"], saved["own"]);
    let path = r.docker.own_path().expect("a folder to keep them in");
    assert!(std::fs::read_to_string(&path).unwrap().contains("own-my-emulator"), "kept on the server");

    assert_eq!(fail(do_put_own(&r.app, &who(2, false), list.as_bytes())).0, 403);
    let too_large = format!("{list}{}", " ".repeat(64 << 10));
    assert_eq!(fail(do_put_own(&r.app, &admin, too_large.as_bytes())).0, 400);
    assert_eq!(do_get_own(&r.app, &admin).unwrap().1["own"], saved["own"], "a refusal changes nothing");

    let (_, none) = do_put_own(&r.app, &admin, b"[]").unwrap();
    assert_eq!(none["own"], json!([]));
    wittyplay_emulators::set_own(&[]);
}

/// Saving the emulators' settings writes which changed (`settings`), and starting one writes which firmware
/// files it found (`firmware`): names only, under their topics, at the level a module runs at.
#[tokio::test]
async fn settings_and_firmware_are_logged_under_their_topics() {
    let seen = crate::stderr_log::capture();
    let r = rig().await;
    r.enable(&format!(r#","docker.images":{{"pcsx2":"{TEST_IMAGE}"}}"#)).await;
    let of = |topic: &str| seen.lock().unwrap().iter().filter(|l| l["topic"] == topic).cloned().collect::<Vec<_>>();
    // Other tests of this process write records too, so these look for the ones this test made.
    let saved = of(crate::log::SETTINGS);
    let names = |l: &serde_json::Value| l["keys"].as_str().is_some_and(|k| k.contains("docker.enabled") && k.contains("docker.images"));
    assert!(saved.iter().any(names), "{saved:?}");
    assert!(saved.iter().all(|l| !l.to_string().contains("sha256:")), "names, never values: {saved:?}");

    r.install_record("pcsx2", "pcsx2.AppImage", &[]);
    let held = r.launch(3, 7, "ps2", "pcsx2", &r.rom()).await.unwrap();
    let found = of(crate::log::FIRMWARE);
    let want = json!({"emulator": "pcsx2", "level": "DEBUG", "present": "ps2-*.bin", "missing": ""});
    let same = |l: &serde_json::Value| want.as_object().unwrap().iter().all(|(k, v)| l[k] == *v);
    assert!(found.iter().any(same), "{found:?}");
    r.docker.stop(&held.id).await.unwrap();
}
