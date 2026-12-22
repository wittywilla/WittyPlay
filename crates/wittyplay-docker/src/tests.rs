// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tests of the spec, the lifecycle and the settings, against the fake runtime.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::*;

const PINNED: &str = "ghcr.io/wittywilla/wittyplay-emu-test:1@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A path that is absolute on every system: Windows wants a drive.
pub(crate) fn abs(p: &str) -> String {
    if cfg!(windows) { format!("C:{}", p.replace('/', "\\")) } else { p.to_string() }
}

fn request() -> Request {
    Request {
        session_id: "0123456789abcdef0123456789abcdef".into(),
        user_id: 7,
        emulator: "pcsx2".into(),
        image: PINNED.into(),
        rom: abs("/library/games/ps2/game.iso"),
        save_dir: abs("/data/saves/7/pcsx2"),
        bios_dir: abs("/data/bios/7"),
        cmd: vec!["emu".into(), "/game/game.iso".into()],
        stream: "pipe".into(),
        input_token: new_secret(),
        network: "wittyplay".into(),
        rtp_host: "172.30.0.1".into(),
        rtp_video: 40000,
        rtp_audio: 40002,
        ..Request::default()
    }
}

fn lo() -> IpAddr {
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

/// Checks every security field of the spec, for each way a container can be asked for.
#[test]
fn build_is_hardened() {
    let mut kasm = request();
    kasm.stream = "kasmvnc".into();
    kasm.kasm_token = new_secret();
    let mut looped = request();
    looped.publish_loopback = true;
    let mut gpu = request();
    gpu.gpu = GPU { dri: true, nvidia: true };
    let mut no_bios = request();
    no_bios.bios_dir.clear();
    for (name, r) in [("pipe", request()), ("kasmvnc", kasm), ("loopback", looped), ("gpu", gpu), ("no bios", no_bios)] {
        let s = build(r.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let checks = [
            ("non-root user", s.user == "1000:1000"),
            ("read-only root", s.read_only_root),
            ("cap drop ALL", s.cap_drop == ["ALL"]),
            ("no caps added", s.cap_add.is_empty()),
            ("no-new-privileges", s.security_opt.iter().any(|o| o == "no-new-privileges:true")),
            ("default seccomp (no override)", !s.security_opt.iter().any(|o| o.starts_with("seccomp"))),
            ("not privileged", !s.privileged),
            ("init", s.init),
            ("pids limit", s.pids_limit == DEFAULT_PIDS),
            ("memory limit", s.memory_bytes == DEFAULT_MEMORY_MB << 20),
            ("cpu limit", s.nano_cpus == (DEFAULT_CPUS * 1e9) as i64),
            ("tmpfs /tmp", s.tmpfs["/tmp"].contains("noexec") && s.tmpfs["/tmp"].contains("nosuid")),
            ("own network", s.network == "wittyplay"),
            ("labels", s.labels[LABEL_MANAGED] == "true" && s.labels[LABEL_SESSION] == r.session_id && s.labels[LABEL_USER] == "7"),
            ("pinned image", s.image == PINNED),
            ("passes check", check(&s).is_ok()),
        ];
        for (what, ok) in checks {
            assert!(ok, "{name}: {what}: {s:?}");
        }
        // Mounts: the game read-only, saves read-write, BIOS read-only and only if given.
        let rom = s.mounts.iter().find(|m| m.source == r.rom);
        let saves = s.mounts.iter().find(|m| m.source == r.save_dir);
        let bios = s.mounts.iter().find(|m| m.source == r.bios_dir);
        assert!(rom.is_some_and(|m| m.read_only) && saves.is_some_and(|m| !m.read_only), "{name}: mounts: {:?}", s.mounts);
        assert!(r.bios_dir.is_empty() != bios.is_some() && bios.is_none_or(|m| m.read_only), "{name}: bios mount: {:?}", s.mounts);
        assert!(s.mounts.len() <= 3, "{name}: more mounts than needed: {:?}", s.mounts);
        // Ports only on loopback, and only when asked.
        assert!(r.publish_loopback || s.publish.is_empty(), "{name}: published without being asked: {:?}", s.publish);
        for p in &s.publish {
            assert_eq!(p.host_ip, lo(), "{name}: published on {}", p.host_ip);
        }
        // GPU only when asked.
        assert!(
            r.gpu.dri == s.devices.iter().any(|d| d == "/dev/dri") && r.gpu.nvidia == s.nvidia_gpus,
            "{name}: gpu: {:?} {}",
            s.devices,
            s.nvidia_gpus
        );
    }
}

#[test]
fn build_refuses() {
    type Mut = Box<dyn Fn(&mut Request)>;
    let muts: Vec<(&str, Mut)> = vec![
        ("unpinned image", Box::new(|r| r.image = "ghcr.io/a/b:latest".into())),
        ("root", Box::new(|r| r.limits.uid = -1)),
        ("relative rom", Box::new(|r| r.rom = "game.iso".into())),
        ("dotdot save", Box::new(|r| r.save_dir = "/data/../etc".into())),
        ("etc", Box::new(|r| r.save_dir = "/etc".into())),
        ("docker socket", Box::new(|r| r.bios_dir = "/var/run/docker.sock".into())),
        ("host network", Box::new(|r| r.network = "host".into())),
        ("no network", Box::new(|r| r.network.clear())),
        ("default bridge", Box::new(|r| r.network = "bridge".into())),
        ("bad session", Box::new(|r| r.session_id = "../x".into())),
        ("ld_preload", Box::new(|r| r.env = vec!["LD_PRELOAD=/x.so".into()])),
        ("own variable", Box::new(|r| r.env = vec!["WITTYPLAY_STREAM=other".into()])),
        ("kasm without pw", Box::new(|r| r.stream = "kasmvnc".into())),
        ("pipe without rtp", Box::new(|r| r.rtp_host.clear())),
        (
            "a desktop with nowhere for its sound",
            Box::new(|r| {
                r.stream = "kasmvnc".into();
                r.kasm_token = new_secret();
                r.rtp_audio = 0;
            }),
        ),
    ];
    for (name, m) in muts {
        let mut r = request();
        m(&mut r);
        assert!(build(r).is_err(), "{name}: accepted");
    }
}

#[test]
fn check_refuses_weakened_specs() {
    let good = build(request()).unwrap();
    type Mut = Box<dyn Fn(&mut Spec)>;
    let muts: Vec<(&str, Mut)> = vec![
        ("root", Box::new(|s| s.user = "0:0".into())),
        ("writable", Box::new(|s| s.read_only_root = false)),
        ("caps", Box::new(|s| s.cap_add = vec!["SYS_ADMIN".into()])),
        ("no nnp", Box::new(|s| s.security_opt.clear())),
        ("unconfined", Box::new(|s| s.security_opt.push("seccomp=unconfined".into()))),
        ("privileged", Box::new(|s| s.privileged = true)),
        ("no pids", Box::new(|s| s.pids_limit = 0)),
        ("no memory", Box::new(|s| s.memory_bytes = 0)),
        (
            "public port",
            Box::new(|s| s.publish = vec![Publish { port: 1, proto: "tcp".into(), host_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED) }]),
        ),
        ("rom writable", Box::new(|s| s.mounts[0].read_only = false)),
        ("device", Box::new(|s| s.devices = vec!["/dev/kvm".into()])),
        ("no label", Box::new(|s| s.labels.clear())),
        ("no cpu", Box::new(|s| s.nano_cpus = 0)),
        ("no init", Box::new(|s| s.init = false)),
        ("apparmor off", Box::new(|s| s.security_opt.push("apparmor=unconfined".into()))),
        ("cap drop few", Box::new(|s| s.cap_drop = vec!["NET_RAW".into()])),
        ("host network", Box::new(|s| s.network = "host".into())),
        ("no network", Box::new(|s| s.network = "none".into())),
        ("another's network", Box::new(|s| s.network = "container:abc".into())),
        ("tag only", Box::new(|s| s.image = "ghcr.io/a/b:latest".into())),
        ("no image", Box::new(|s| s.image.clear())),
        ("exec tmp", Box::new(|s| s.tmpfs = [("/tmp".to_string(), "rw,exec,nosuid,nodev".to_string())].into())),
        ("suid tmp", Box::new(|s| s.tmpfs = [("/tmp".to_string(), "rw,noexec,nodev".to_string())].into())),
        ("no tmp", Box::new(|s| s.tmpfs.clear())),
        (
            "docker socket",
            Box::new(|s| {
                s.mounts.push(Mount { source: "/var/run/docker.sock".into(), target: "/saves/docker.sock".into(), read_only: false })
            }),
        ),
        ("a socket by another name", Box::new(|s| s.mounts[1].source = "/home/me/.docker/run/docker.sock".into())),
        ("podman socket", Box::new(|s| s.mounts[1].source = "/run/user/1000/podman/podman.sock".into())),
        ("etc under saves", Box::new(|s| s.mounts[1].source = "/etc/cron.d".into())),
        ("an extra mount", Box::new(|s| s.mounts.push(Mount { source: "/home/me".into(), target: "/host".into(), read_only: false }))),
        (
            "two games",
            Box::new(|s| s.mounts.push(Mount { source: "/library/other.iso".into(), target: "/game/other.iso".into(), read_only: true })),
        ),
        ("bios writable", Box::new(|s| s.mounts[2].read_only = false)),
        ("ld_preload", Box::new(|s| s.env.push("LD_PRELOAD=/saves/x.so".into()))),
        ("local on a daemon", Box::new(|s| s.local = true)),
    ];
    for (name, m) in muts {
        let mut s = good.clone();
        m(&mut s);
        assert!(check(&s).is_err(), "{name}: passed check");
        let f = Fake::new();
        let r = tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f.create(&s));
        assert!(r.is_err(), "{name}: the runtime created it");
    }
}

/// Counts up from 100; tests build specs from several tasks at once.
static SPEC_USER: AtomicI64 = AtomicI64::new(100);

fn spec(session: &str) -> Spec {
    let mut r = request();
    r.session_id = session.into();
    // Each session is someone else's, as one person only ever has one.
    r.user_id = SPEC_USER.fetch_add(1, Ordering::SeqCst) + 1;
    build(r).unwrap()
}

#[derive(Clone)]
struct Clock {
    base: Instant,
    off: Arc<Mutex<Duration>>,
}

impl Clock {
    fn new() -> Self {
        Clock { base: Instant::now(), off: Arc::default() }
    }
    fn now_fn(&self) -> NowFn {
        let c = self.clone();
        Arc::new(move || c.base + *c.off.lock().unwrap())
    }
    fn add(&self, d: Duration) {
        *self.off.lock().unwrap() += d;
    }
}

fn lifecycle(f: &Arc<Fake>) -> Lifecycle {
    Lifecycle::new(f.clone())
}

#[tokio::test]
async fn lifecycle_idle_and_lifetime() {
    let f = Arc::new(Fake::new());
    let clk = Clock::new();
    let mut l = lifecycle(&f);
    l.idle = Duration::from_secs(60);
    l.max_lifetime = Duration::from_secs(3600);
    l.now = Some(clk.now_fn());
    l.max = 4;

    let a = l.start(&spec("aaaaaaaaaaaaaaaa")).await.unwrap();
    let b = l.start(&spec("bbbbbbbbbbbbbbbb")).await.unwrap();
    clk.add(Duration::from_secs(50));
    l.touch("bbbbbbbbbbbbbbbb");
    clk.add(Duration::from_secs(20)); // a: 70 s idle; b: 20 s
    l.reap().await;
    assert!(a.is_done(), "an idle container wasn't stopped");
    assert!(a.reason() == "idle" && l.get("bbbbbbbbbbbbbbbb").is_some(), "reason {:?}", a.reason());
    // However busy, b ends at its lifetime.
    for _ in 0..70 {
        clk.add(Duration::from_secs(60));
        l.touch("bbbbbbbbbbbbbbbb");
        l.reap().await;
    }
    assert_eq!(b.reason(), "lifetime", "b ended for {:?}", b.reason());
    assert_eq!(f.live(), 0, "{} containers left", f.live());
}

#[tokio::test]
async fn lifecycle_exited_by_itself() {
    let f = Arc::new(Fake::new());
    let l = lifecycle(&f);
    let c = l.start(&spec("cccccccccccccccc")).await.unwrap();
    f.exit(&c.id);
    l.reap().await;
    assert!(c.reason() == "exited" && f.live() == 0, "reason {:?}, live {}", c.reason(), f.live());
    assert_eq!(c.last_log(), "fake logs\n");
}

#[tokio::test]
async fn lifecycle_orphan_sweep() {
    let f = Arc::new(Fake::new());
    let managed = |s: &str| BTreeMap::from([(LABEL_MANAGED.to_string(), "true".to_string()), (LABEL_SESSION.to_string(), s.to_string())]);
    let orphan = f.add(managed("old"), true);
    let exited = f.add(managed("older"), false);
    let other = f.add(BTreeMap::from([("com.example".to_string(), "yes".to_string())]), true); // not ours: never touched
    let l = lifecycle(&f);
    let mine = l.start(&spec("dddddddddddddddd")).await.unwrap();
    let (n, err) = l.sweep_orphans().await;
    assert!(err.is_none() && n == 2, "removed {n}, {err:?}");
    assert!(f.container(&orphan).unwrap().removed && f.container(&exited).unwrap().removed, "an orphan was left");
    assert!(!f.container(&other).unwrap().removed, "someone else's container was removed");
    assert!(!f.container(&mine.id).unwrap().removed, "a running session's container was removed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lifecycle_concurrency_limit() {
    let f = Arc::new(Fake::new());
    let mut l = lifecycle(&f);
    l.max = 2;
    let l = Arc::new(l);
    let ids = ["1111111111111111", "2222222222222222", "3333333333333333", "4444444444444444", "5555555555555555"];
    let mut tasks = Vec::new();
    for id in ids {
        let l = l.clone();
        let s = spec(id);
        tasks.push(tokio::spawn(async move { l.start(&s).await.map(|_| ()) }));
    }
    let (mut started, mut busy) = (0, 0);
    for t in tasks {
        match t.await.unwrap() {
            Ok(()) => started += 1,
            Err(Error::Busy) => busy += 1,
            Err(e) => panic!("{e}"),
        }
    }
    assert!(
        started == 2 && busy == 3 && l.count() == 2 && f.live() == 2,
        "started {started}, busy {busy}, count {}, live {}",
        l.count(),
        f.live()
    );
    // Room again once one stops.
    let running = ids.iter().find(|id| l.get(id).is_some()).unwrap();
    l.stop(running).await.unwrap();
    l.start(&spec("6666666666666666")).await.unwrap();
}

#[tokio::test]
async fn lifecycle_cleans_up_a_failed_start() {
    let f = Arc::new(Fake::new());
    f.fail_next_start("boom");
    let l = lifecycle(&f);
    assert!(l.start(&spec("eeeeeeeeeeeeeeee")).await.is_err(), "no error");
    assert!(f.live() == 0 && l.count() == 0, "left behind: live {} count {}", f.live(), l.count());
}

#[tokio::test]
async fn unavailable_is_reported() {
    let f = Arc::new(Fake::new());
    f.set_down(true);
    let st = f.available().await;
    assert!(!st.available && !st.error.is_empty(), "{st:?}");
    let l = lifecycle(&f);
    assert!(l.start(&spec("ffffffffffffffff")).await.is_err(), "started with Docker down");
}

#[tokio::test]
async fn lifecycle_pause_and_resume() {
    let f = Arc::new(Fake::new());
    let l = lifecycle(&f);
    let c = l.start(&spec("aaaaaaaaaaaaaaaa")).await.unwrap();
    l.pause(&c.session_id).await.unwrap();
    assert!(c.paused());
    assert!(f.inspect(&c.id).await.unwrap().paused, "the runtime wasn't asked to pause");
    // Pausing twice is nothing; a paused game still counts, and still stops cleanly.
    l.pause(&c.session_id).await.unwrap();
    assert_eq!(l.count(), 1);
    l.resume(&c.session_id).await.unwrap();
    assert!(!c.paused());
    assert!(matches!(l.pause("nobody").await, Err(Error::NoContainer)), "pausing nothing");
    l.pause(&c.session_id).await.unwrap();
    l.stop(&c.session_id).await.unwrap();
    assert_eq!(f.live(), 0, "stopping a paused game: {} live", f.live());
}

#[tokio::test]
async fn lifecycle_one_game_each() {
    let f = Arc::new(Fake::new());
    let mut l = lifecycle(&f);
    l.max = 4;
    let first = spec("aaaaaaaaaaaaaaaa");
    let mut second = spec("bbbbbbbbbbbbbbbb");
    second.labels = BTreeMap::from([
        (LABEL_MANAGED.to_string(), "true".to_string()),
        (LABEL_SESSION.to_string(), "bbbbbbbbbbbbbbbb".to_string()),
        (LABEL_USER.to_string(), first.labels[LABEL_USER].clone()),
        (LABEL_EMU.to_string(), "pcsx2".to_string()),
    ]);
    let a = l.start(&first).await.unwrap();
    let b = l.start(&second).await.unwrap();
    a.done().await;
    assert!(
        a.reason() == "replaced" && l.count() == 1 && l.get(&b.session_id).is_some() && f.live() == 1,
        "reason {:?}, count {}, live {}",
        a.reason(),
        l.count(),
        f.live()
    );
}

/// The sandbox without Docker gets the same hardened spec, with no image, no network and no ports, and nothing
/// can turn a Docker spec into one or back.
#[test]
fn local_spec() {
    let mut r = request();
    r.local = true;
    r.image.clear();
    r.io_dir = abs("/tmp/wp-io-1");
    r.network.clear();
    let s = build(r.clone()).unwrap();
    assert!(
        s.local
            && s.image.is_empty()
            && s.network == LOCAL_NETWORK
            && s.publish.is_empty()
            && s.read_only_root
            && s.pids_limit > 0
            && s.memory_bytes > 0
            && s.nano_cpus > 0,
        "local spec: {s:?}"
    );
    check(&s).unwrap();
    let env = s.env.join("\n");
    for want in [format!("WITTYPLAY_IO={CONTAINER_IO}"), "WITTYPLAY_RTP_HOST=127.0.0.1".to_string(), "WITTYPLAY_RTP_VIDEO=5004".to_string()]
    {
        assert!(env.contains(&want), "the environment lacks {want}");
    }
    assert!(s.mounts.iter().any(|m| m.target == CONTAINER_IO && m.source == abs("/tmp/wp-io-1")), "no socket folder: {:?}", s.mounts);
    type Mut = Box<dyn Fn(&mut Request)>;
    let muts: Vec<(&str, Mut)> = vec![
        ("with an image", Box::new(|r| r.image = PINNED.into())),
        (
            "as a desktop",
            Box::new(|r| {
                r.stream = "kasmvnc".into();
                r.kasm_token = new_secret();
            }),
        ),
        ("with a port", Box::new(|r| r.publish_loopback = true)),
        ("without a socket", Box::new(|r| r.io_dir.clear())),
    ];
    for (name, m) in muts {
        let mut bad = r.clone();
        m(&mut bad);
        assert!(build(bad).is_err(), "a local sandbox {name} was accepted");
    }
    let mut docker = s.clone();
    docker.local = false;
    assert!(check(&docker).is_err(), "a spec with no network and no image passed as Docker's");
    // The socket's folder is only ever mounted in a local sandbox.
    let mut d = build(request()).unwrap();
    d.mounts.push(Mount { source: "/tmp/x".into(), target: CONTAINER_IO.into(), read_only: false });
    assert!(check(&d).is_err(), "a container was given the local sandbox's socket folder");
}

#[test]
fn host_spec() {
    let mut r = request();
    r.host = true;
    r.image.clear();
    r.network.clear();
    r.rtp_host = "127.0.0.1".into();
    r.encoder = "videotoolbox".into();
    let s = build(r.clone()).unwrap();
    assert!(s.host && s.network == HOST_NETWORK && s.image.is_empty());
    check(&s).unwrap();
    let mut off = r.clone();
    off.rtp_host = "10.0.0.2".into();
    assert!(build(off).is_err(), "an emulator on this machine streaming off loopback was built");
    let mut both = r.clone();
    both.local = true;
    assert!(build(both).is_err());
    let mut dev = s.clone();
    dev.devices = vec!["/dev/dri".into()];
    assert!(check(&dev).is_err());
    let mut docker = s;
    docker.host = false;
    assert!(check(&docker).is_err());
}

#[test]
fn stream_settings_reach_the_container() {
    let mut r = request();
    (r.width, r.height, r.fps, r.kbps, r.keys) = (1920, 1080, 30, 3000, r#"[{"a":"c"}]"#.into());
    let s = build(r).unwrap();
    let env = s.env.join("\n");
    for want in
        ["WITTYPLAY_WIDTH=1920", "WITTYPLAY_HEIGHT=1080", "WITTYPLAY_FPS=30", "WITTYPLAY_KBPS=3000", r#"WITTYPLAY_KEYS=[{"a":"c"}]"#]
    {
        assert!(env.contains(want), "the environment lacks {want}:\n{env}");
    }
    let d = build(request()).unwrap();
    let e = d.env.join("\n");
    assert!(e.contains("WITTYPLAY_WIDTH=1280") && e.contains("WITTYPLAY_KBPS=6000"), "defaults: {e}");
    type Mut = Box<dyn Fn(&mut Request)>;
    let muts: Vec<(&str, Mut)> = vec![
        ("odd width", Box::new(|r| (r.width, r.height) = (1281, 720))),
        ("huge", Box::new(|r| (r.width, r.height) = (7680, 4320))),
        ("no frames", Box::new(|r| r.fps = 1)),
        ("no bitrate", Box::new(|r| r.kbps = 5)),
        ("unknown encoder", Box::new(|r| r.encoder = "sh -c".into())),
        ("vaapi, no card", Box::new(|r| r.encoder = "vaapi".into())),
        ("keys with a line break", Box::new(|r| r.keys = "[]\nLD_PRELOAD=x".into())),
    ];
    for (name, m) in muts {
        let mut bad = request();
        m(&mut bad);
        assert!(build(bad).is_err(), "{name}: accepted");
    }
    let mut gpu = request();
    gpu.encoder = "vaapi".into();
    gpu.gpu.dri = true;
    let s = build(gpu).unwrap();
    assert!(s.env.iter().any(|e| e == "WITTYPLAY_ENCODER=vaapi"), "vaapi with the card passed through");
}

#[tokio::test]
async fn images_built_here() {
    let id = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    assert!(
        pinned(id) && local_image(id) && !local_image(PINNED) && !pinned("sha256:abc") && !pinned("myimage") && !pinned("myimage:latest"),
        "what counts as pinned is wrong"
    );
    let mut r = request();
    r.image = id.into();
    let s = build(r).unwrap();
    // It's never pulled: there's nowhere to pull an id from.
    let f = Arc::new(Fake::new());
    let mut l = lifecycle(&f);
    l.pull = true;
    l.start(&s).await.unwrap();
    assert!(f.pulled().is_empty(), "pulled {:?}", f.pulled());
    l.start(&spec("cccccccccccccccc")).await.unwrap();
    assert_eq!(f.pulled().len(), 1, "a registry image wasn't pulled: {:?}", f.pulled());
}

#[test]
fn host_paths_are_refused_or_taken() {
    use crate::spec::host_path;
    for p in [
        "/",
        "/etc",
        "/etc/shadow",
        "/proc/1/root",
        "/sys/kernel",
        "/dev/sda",
        "/boot/efi",
        "/root/.ssh",
        "/run",
        "/var",
        "/usr",
        "/home",
        "/var/run/docker.sock",
        "/run/docker/x",
        "/var/lib/docker/volumes",
        "/run/user/1000/docker.sock",
        "/x/containerd.sock",
        "relative",
        "/a/../b",
        "/a/",
        "",
    ] {
        assert!(host_path(p).is_err(), "{p:?} can be mounted");
    }
    for p in [
        "/library/games/ps2/game.iso",
        "/run/media/me/Disk/games/a.iso",
        "/home/me/games",
        "/var/lib/wittymediaserver/modules/wittyplay/docker/saves/7/pcsx2",
        "/mnt/nas/bios",
    ] {
        let p = abs(p);
        host_path(&p).unwrap_or_else(|e| panic!("{p:?}: {e}"));
    }
}

#[test]
fn settings_runtime() {
    let mut s = Settings { enabled: true, runtime: RUNTIME_LOCAL.into(), ..Settings::default() };
    // The local sandbox streams everything, whatever the list or an override says of a desktop.
    assert_eq!(choose(&s, true, "cemu", "kasmvnc").unwrap(), Backend::LocalWebRTC);
    s.overrides.insert("cemu".into(), Backend::Process);
    assert!(choose(&s, true, "cemu", "kasmvnc").is_err(), "an emulator turned off ran in the local sandbox");
    s.runtime = "chroot".into();
    assert!(s.clean().is_err(), "an unknown runtime was accepted");
}

#[test]
fn server_in_a_containers_host_paths() {
    let s = Settings {
        host_paths: BTreeMap::from([
            ("/config".to_string(), "/srv/wms/config".to_string()),
            ("/config/modules".to_string(), "/fast/modules".to_string()),
            ("/media".to_string(), "/volume1/media".to_string()),
            ("/x".to_string(), String::new()),
        ]),
        ..Settings::default()
    };
    let mut s = s.clean().unwrap();
    for (input, want) in [
        ("/config/modules/wittyplay/data/saves/1", "/fast/modules/wittyplay/data/saves/1"),
        ("/config/bios", "/srv/wms/config/bios"),
        ("/media/games/a.iso", "/volume1/media/games/a.iso"),
        ("/configuration/a", "/configuration/a"),
        ("/elsewhere", "/elsewhere"),
    ] {
        assert_eq!(s.host_path(input), want, "{input}");
    }
    assert!(!s.host_paths.contains_key("/x"), "an empty host path was kept");
    s.host_paths = BTreeMap::from([("config".to_string(), "/srv".to_string())]);
    assert!(s.clean().is_err(), "a relative folder was taken");
}

#[test]
fn redact_keys_hides_only_the_key() {
    let hex = "0123456789abcdef".repeat(2);
    let input = format!("loading prod.keys\nheader_key = {hex}\nframe 42 hash {hex}\n");
    let out = redact_keys(&input);
    assert!(!out.contains(&format!("header_key = {hex}")) && out.contains("header_key = [hidden]"), "a key's value wasn't hidden: {out:?}");
    assert!(out.contains("loading prod.keys") && out.contains(&format!("hash {hex}")), "more than the key was hidden: {out:?}");
}

#[test]
fn app_run_only_for_app_images() {
    let mut plain = request();
    plain.program_dir = abs("/data/emulators/pcsx2/2.2.0");
    let s = build(plain.clone()).unwrap();
    assert!(!s.tmpfs.contains_key(CONTAINER_APP_RUN), "a program that isn't an AppImage got {CONTAINER_APP_RUN}: {:?}", s.tmpfs);
    for (target, opts) in &s.tmpfs {
        assert!(opts.contains("noexec"), "tmpfs {target} allows exec: {opts}");
    }
    assert!(
        !s.env.iter().any(|e| e.starts_with("APPIMAGE_EXTRACT_AND_RUN=")),
        "APPIMAGE_EXTRACT_AND_RUN set for a program that isn't an AppImage"
    );

    let mut app = plain.clone();
    app.app_image = true;
    let s = build(app).unwrap();
    let opts = s.tmpfs.get(CONTAINER_APP_RUN).unwrap_or_else(|| panic!("an AppImage has no {CONTAINER_APP_RUN}: {:?}", s.tmpfs));
    let o: Vec<&str> = opts.split(',').collect();
    for want in ["exec", "nosuid", "nodev", "mode=0700", "uid=1000", "gid=1000"] {
        assert!(o.contains(&want), "{CONTAINER_APP_RUN} is missing {want:?}: {opts}");
    }
    assert!(!o.contains(&"noexec") && !o.contains(&"suid") && !o.contains(&"dev"), "{CONTAINER_APP_RUN} has conflicting options: {opts}");
    for (target, opts) in &s.tmpfs {
        assert!(target == CONTAINER_APP_RUN || opts.contains("noexec"), "tmpfs {target} allows exec beside the AppImage's: {opts}");
    }
    assert!(
        s.env.iter().any(|e| *e == format!("TMPDIR={CONTAINER_APP_RUN}")) && s.env.iter().any(|e| e == "APPIMAGE_EXTRACT_AND_RUN=1"),
        "an AppImage isn't pointed at {CONTAINER_APP_RUN}: {:?}",
        s.env
    );
    check(&s).unwrap_or_else(|e| panic!("check refuses build's own AppImage spec: {e}"));

    // An AppImage needs the folder it's in.
    let mut no_dir = request();
    no_dir.app_image = true;
    assert!(build(no_dir).is_err(), "an AppImage without an emulator folder was accepted");
}

#[test]
fn program_folder_is_read_only() {
    let mut r = request();
    r.program_dir = abs("/data/emulators/pcsx2/2.2.0");
    r.app_image = true;
    let mut s = build(r.clone()).unwrap();
    let i = s
        .mounts
        .iter()
        .position(|m| m.target == CONTAINER_PROGRAM)
        .unwrap_or_else(|| panic!("no {CONTAINER_PROGRAM} mount: {:?}", s.mounts));
    assert!(
        s.mounts[i].source == r.program_dir && s.mounts[i].read_only,
        "the emulator's folder isn't mounted read-only from {}: {:?}",
        r.program_dir,
        s.mounts[i]
    );
    s.mounts[i].read_only = false;
    assert!(check(&s).is_err(), "check accepted a writable emulator folder");
    for bad in ["relative/dir", "/proc/1", "/var/run/docker.sock", "/data/../etc"] {
        let mut r = request();
        r.program_dir = bad.into();
        assert!(build(r).is_err(), "emulator folder {bad:?} was accepted");
    }
}

/// No tmpfs but /run/app may allow exec, and none may allow suid or devices.
#[test]
fn check_refuses_exec_tmpfs() {
    let s = build(request()).unwrap();
    type Mut = Box<dyn Fn(&mut Spec)>;
    let muts: Vec<(&str, Mut)> = vec![
        (
            "exec /tmp",
            Box::new(|s| {
                s.tmpfs.insert("/tmp".into(), "rw,exec,nosuid,nodev,size=64m".into());
            }),
        ),
        (
            "suid /run/app",
            Box::new(|s| {
                s.tmpfs.insert(CONTAINER_APP_RUN.into(), "rw,exec,nodev,size=64m".into());
            }),
        ),
        (
            "dev /run/app",
            Box::new(|s| {
                s.tmpfs.insert(CONTAINER_APP_RUN.into(), "rw,exec,nosuid,size=64m".into());
            }),
        ),
        (
            "exec elsewhere",
            Box::new(|s| {
                s.tmpfs.insert("/opt/x".into(), "rw,exec,nosuid,nodev".into());
            }),
        ),
        (
            "home without dev",
            Box::new(|s| {
                s.tmpfs.insert(CONTAINER_EMU_HOME.into(), "rw,noexec,nosuid".into());
            }),
        ),
    ];
    for (name, m) in muts {
        let mut c = s.clone();
        m(&mut c);
        assert!(check(&c).is_err(), "{name}: check accepted {:?}", c.tmpfs);
    }
}

#[test]
fn settings_round_trip_and_schema() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("sub").join("docker.json");
    assert_eq!(Settings::load(&p).unwrap(), Settings::default(), "a file that isn't there is the defaults");
    let mut s = Settings { enabled: true, max_containers: 3, gpu: GPU { dri: true, nvidia: false }, ..Settings::default() };
    s.overrides.insert("cemu".into(), Backend::DockerKasmVNC);
    s.save(&p).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(text.contains("\"docker.enabled\": true") && text.contains("\"docker.gpu\"") && text.contains("\"DRI\": true"), "{text}");
    assert_eq!(Settings::load(&p).unwrap(), s);
    std::fs::write(&p, "{ not json").unwrap();
    assert!(Settings::load(&p).unwrap_err().to_string().contains("unreadable"));
    std::fs::write(&p, r#"{"docker.maxContainers": 99}"#).unwrap();
    assert!(Settings::load(&p).is_err(), "too many containers");
    // Absent keys keep the defaults.
    std::fs::write(&p, r#"{"docker.enabled": true}"#).unwrap();
    let l = Settings::load(&p).unwrap();
    assert!(l.enabled && l.network == "wittyplay" && !l.runtime.is_empty());
    let emus = [Choice { value: "cemu".into(), label: "Cemu".into() }];
    let f = schema(&emus);
    assert_eq!(f.first().map(|f| f.key.as_str()), Some("docker.enabled"));
    assert!(f.iter().all(|f| f.scope == "admin") && f.len() == 15);
    let mut bad = Settings::default();
    bad.images.insert("cemu".into(), "repo/x:latest".into());
    assert!(bad.clean().unwrap_err().is_not_pinned());
    let mut bad = Settings::default();
    bad.overrides.insert("cemu".into(), Backend::HostWebRTC);
    assert!(bad.clean().is_err());
    assert!(choose(&Settings::default(), true, "cemu", "pipe").is_err(), "off by default");
    assert_eq!(choose(&Settings::default(), false, "", "").unwrap(), Backend::Process);
    assert_eq!(default_runtime("darwin"), RUNTIME_HOST);
    assert_eq!(default_runtime("freebsd"), RUNTIME_LOCAL);
    assert_eq!(default_runtime("linux"), RUNTIME_DOCKER);
    assert_eq!(runtime_choices("windows").len(), 2);
}
