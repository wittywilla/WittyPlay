// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The engine against a daemon made up for the test (a Unix socket answering from a table), and, ignored, a
//! real one.

use super::*;
use crate::{Request, build, new_secret};

const BUSYBOX: &str = "docker.io/library/busybox:1.36.1@sha256:73aaf090f3d85aa34ee199857f03fa3a95c8ede2ffd4cc2cdb5b94e566b11662";

fn req(image: &str) -> Request {
    Request {
        session_id: "0123456789abcdef0123456789abcdef".into(),
        user_id: 7,
        emulator: "busybox".into(),
        image: image.into(),
        rom: crate::tests::abs("/library/game.iso"),
        save_dir: crate::tests::abs("/data/saves/7"),
        program_dir: crate::tests::abs("/data/emulators/x"),
        app_image: true,
        publish_loopback: true,
        cmd: vec!["sleep".into(), "300".into()],
        stream: "kasmvnc".into(),
        kasm_token: new_secret(),
        rtp_host: "127.0.0.1".into(),
        rtp_audio: 40002,
        input_token: new_secret(),
        network: "wittyplay".into(),
        ..Request::default()
    }
}

#[test]
fn the_create_body_carries_every_field() {
    let s = build(req(BUSYBOX)).unwrap();
    let b = create_body(&s);
    let h = &b["HostConfig"];
    assert_eq!(b["User"], "1000:1000");
    assert_eq!(h["ReadonlyRootfs"], true);
    assert_eq!(h["CapDrop"], json!(["ALL"]));
    assert_eq!(h["CapAdd"], json!([]));
    assert_eq!(h["SecurityOpt"], json!(["no-new-privileges:true"]));
    assert_eq!(h["Privileged"], false);
    assert_eq!(h["Init"], true);
    assert_eq!(h["Memory"], h["MemorySwap"], "no swap beyond the limit");
    assert_eq!(h["NetworkMode"], "wittyplay");
    assert!(h["Tmpfs"]["/tmp"].as_str().unwrap().contains("noexec"));
    assert!(h["Tmpfs"]["/run/app"].as_str().unwrap().contains(",exec,"));
    assert_eq!(b["Labels"][LABEL_MANAGED], "true");
    assert_eq!(b["StopTimeout"], 20);
    let ro: Vec<(String, bool)> = h["Mounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["Target"].as_str().unwrap().to_string(), m["ReadOnly"].as_bool().unwrap()))
        .collect();
    assert!(ro.contains(&("/saves".to_string(), false)) && ro.contains(&("/opt/emulator".to_string(), true)), "{ro:?}");
    assert!(h["Mounts"][0]["BindOptions"]["Propagation"] == "rprivate");
    assert_eq!(h["PortBindings"]["6901/tcp"][0]["HostIp"], "127.0.0.1");
    assert_eq!(h["PortBindings"]["6901/tcp"][0]["HostPort"], "");
    assert!(b["ExposedPorts"]["7000/tcp"].is_object());
    let mut gpu = req(BUSYBOX);
    gpu.gpu = crate::GPU { dri: true, nvidia: true };
    let b = create_body(&build(gpu).unwrap());
    assert_eq!(b["HostConfig"]["Devices"][0]["PathOnHost"], "/dev/dri");
    assert_eq!(b["HostConfig"]["DeviceRequests"][0]["Driver"], "nvidia");
    assert_eq!(b["HostConfig"]["DeviceRequests"][0]["Count"], -1);
}

#[test]
fn pulls_split_the_digest_from_the_name() {
    assert_eq!(
        pull_parts(BUSYBOX),
        ("docker.io/library/busybox".to_string(), "sha256:73aaf090f3d85aa34ee199857f03fa3a95c8ede2ffd4cc2cdb5b94e566b11662".to_string())
    );
    assert_eq!(pull_parts("localhost:5000/a/b@sha256:aa").0, "localhost:5000/a/b");
    assert_eq!(enc("a b/c:d"), "a%20b%2Fc%3Ad");
}

#[test]
fn logs_are_demultiplexed_and_capped() {
    let mut data = Vec::new();
    for (stream, text) in [(1u8, "hello "), (2u8, "world\n")] {
        data.extend_from_slice(&[stream, 0, 0, 0]);
        data.extend_from_slice(&(text.len() as u32).to_be_bytes());
        data.extend_from_slice(text.as_bytes());
    }
    assert_eq!(demux_logs(&data, 1000), b"hello world\n");
    assert_eq!(demux_logs(&data, 8), b"hello wo");
    assert_eq!(go_arch("x86_64"), "amd64");
    assert_eq!(go_arch("aarch64"), "arm64");
    assert_eq!(go_arch("armv7l"), "arm");
    assert_eq!(negotiated("1.43"), "v1.43");
    assert_eq!(negotiated("1.99"), "v1.52");
    assert_eq!(negotiated(""), "v1.41");
}

#[test]
fn inspect_is_read_into_info() {
    let v = json!({
        "Id": "abc", "Name": "/wittyplay-x", "Image": "sha256:1", "Created": "2024-02-29T12:34:56.5Z",
        "Config": {"Labels": {"wittyplay.managed": "true"}},
        "State": {"Running": true, "Paused": false, "Status": "running"},
        "NetworkSettings": {"Networks": {"wittyplay": {"IPAddress": "172.30.0.2"}},
            "Ports": {"6901/tcp": [{"HostIp": "127.0.0.1", "HostPort": "49153"}], "7000/tcp": [{"HostIp": "0.0.0.0", "HostPort": "49154"}]}}
    });
    let i = info_from_inspect(&v);
    assert_eq!((i.id.as_str(), i.name.as_str(), i.state.as_str()), ("abc", "wittyplay-x", "running"));
    assert!(i.running && !i.paused);
    assert_eq!(i.ip, Some("172.30.0.2".parse().unwrap()));
    assert_eq!(i.host_ports.get("6901/tcp"), Some(&49153));
    assert!(!i.host_ports.contains_key("7000/tcp"), "only loopback ports count");
    assert_eq!(i.created, 1_709_210_096);
}

#[cfg(unix)]
mod mock {
    use super::*;
    use std::sync::{Arc, Mutex};

    use hyper::body::Incoming;
    use hyper::service::service_fn;
    use hyper::{Response, StatusCode};

    type Log = Arc<Mutex<Vec<(String, String, String)>>>;

    /// A daemon on a socket in `dir`, answering from `answer(method, path)`, recording what it was sent.
    async fn daemon(dir: &std::path::Path, answer: fn(&str, &str) -> (u16, Vec<u8>)) -> (Engine, Log) {
        let sock = dir.join("docker.sock");
        let l = tokio::net::UnixListener::bind(&sock).unwrap();
        let log: Log = Arc::default();
        let seen = log.clone();
        tokio::spawn(async move {
            loop {
                let Ok((s, _)) = l.accept().await else { return };
                let seen = seen.clone();
                tokio::spawn(async move {
                    let svc = service_fn(move |r: Incoming_| {
                        let seen = seen.clone();
                        async move {
                            let (parts, body) = r.into_parts();
                            let bytes = body.collect().await.map(|b| b.to_bytes()).unwrap_or_default();
                            let path = parts.uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
                            seen.lock().unwrap().push((
                                parts.method.to_string(),
                                path.clone(),
                                String::from_utf8_lossy(&bytes).to_string(),
                            ));
                            let (code, body) = answer(parts.method.as_str(), &path);
                            let mut r = Response::builder()
                                .status(StatusCode::from_u16(code).unwrap())
                                .header("Api-Version", "1.45")
                                .header("Ostype", "linux");
                            r = r.header("Content-Type", "application/json");
                            Ok::<_, std::convert::Infallible>(r.body(Full::new(Bytes::from(body))).unwrap())
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(s), svc).await;
                });
            }
        });
        (Engine::connect_to(&format!("unix://{}", sock.display())).unwrap(), log)
    }

    type Incoming_ = hyper::Request<Incoming>;

    fn answers(method: &str, path: &str) -> (u16, Vec<u8>) {
        let p = path.split('?').next().unwrap();
        match (method, p) {
            ("GET", "/_ping") => (200, b"OK".to_vec()),
            ("GET", "/v1.45/info") => (
                200,
                br#"{"Architecture":"aarch64","NCPU":4,"MemTotal":8589934592,"SecurityOptions":["name=seccomp","name=rootless"]}"#.to_vec(),
            ),
            ("POST", "/v1.45/containers/create") => (201, br#"{"Id":"deadbeef"}"#.to_vec()),
            ("POST", "/v1.45/images/create") => (200, b"{\"status\":\"Pulling\"}\n{\"error\":\"manifest unknown\"}\n".to_vec()),
            ("POST", "/v1.45/containers/gone/stop") => (404, br#"{"message":"No such container: gone"}"#.to_vec()),
            ("POST", "/v1.45/containers/stopped/stop") => (304, Vec::new()),
            ("GET", "/v1.45/networks/wittyplay") => (
                200,
                br#"{"Id":"n1","Name":"wittyplay","Internal":true,"IPAM":{"Config":[{"Subnet":"172.30.0.0/16","Gateway":"172.30.0.1"}]}}"#
                    .to_vec(),
            ),
            ("GET", "/v1.45/containers/json") => {
                (200, br#"[{"Id":"c1","Names":["/n1"],"Image":"i","Labels":{"a":"b"},"State":"running","Created":1700000000}]"#.to_vec())
            }
            _ => (500, br#"{"message":"unexpected"}"#.to_vec()),
        }
    }

    #[tokio::test]
    async fn available_says_what_it_found() {
        let dir = tempfile::tempdir().unwrap();
        let (e, _) = daemon(dir.path(), answers).await;
        let st = e.available().await;
        assert!(st.available && st.api_version == "1.45" && st.os == "linux", "{st:?}");
        assert!(st.arch == "arm64" && st.cpus == 4 && st.memory_mb == 8192 && st.rootless, "{st:?}");
        let down = Engine::connect_to(&format!("unix://{}/none.sock", dir.path().display())).unwrap();
        let st = down.available().await;
        assert!(!st.available && !st.error.is_empty(), "{st:?}");
        assert!(down.start("x").await.unwrap_err().is_unavailable());
    }

    #[tokio::test]
    async fn create_sends_the_hardened_body_and_refuses_weak_specs() {
        let dir = tempfile::tempdir().unwrap();
        let (e, log) = daemon(dir.path(), answers).await;
        let s = build(req(BUSYBOX)).unwrap();
        assert_eq!(e.create(&s).await.unwrap(), "deadbeef");
        let sent = log.lock().unwrap().clone();
        let (_, path, body) = sent.iter().find(|(m, p, _)| m == "POST" && p.contains("containers/create")).unwrap();
        assert!(path.ends_with("?name=wittyplay-0123456789abcdef"), "{path}");
        let v: Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["HostConfig"]["CapDrop"], json!(["ALL"]));
        let n = sent.len();
        let mut weak = s.clone();
        weak.privileged = true;
        assert!(e.create(&weak).await.unwrap_err().to_string().starts_with("refusing to create a container"));
        let mut local = s.clone();
        local.local = true;
        assert!(e.create(&local).await.is_err());
        assert_eq!(log.lock().unwrap().len(), n, "a refused spec reached the daemon");
    }

    #[tokio::test]
    async fn errors_carry_the_daemons_words() {
        let dir = tempfile::tempdir().unwrap();
        let (e, _) = daemon(dir.path(), answers).await;
        assert_eq!(e.stop("gone", Duration::from_secs(1)).await.unwrap_err().to_string(), "No such container: gone");
        e.stop("stopped", Duration::from_secs(1)).await.unwrap();
        assert_eq!(e.pull(BUSYBOX).await.unwrap_err().to_string(), "manifest unknown");
        assert!(e.pull("busybox:latest").await.unwrap_err().is_not_pinned());
    }

    #[tokio::test]
    async fn networks_and_lists_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let (e, _) = daemon(dir.path(), answers).await;
        let n = e.ensure_network(&NetworkSpec { name: "wittyplay".into(), internal: true }).await.unwrap();
        assert!(n.id == "n1" && n.internal && n.gateway == Some("172.30.0.1".parse().unwrap()), "{n:?}");
        let l = e.list(&[(LABEL_MANAGED.to_string(), "true".to_string())].into()).await.unwrap();
        assert!(l.len() == 1 && l[0].running && l[0].name == "n1" && l[0].labels["a"] == "b", "{l:?}");
    }
}

/// Run with a Docker daemon reachable (`DOCKER_HOST` or the default socket):
///
/// `cargo test -p wittyplay-docker -- --ignored engine_integration`
///
/// It pulls busybox pinned by digest, creates a container from [`build`]'s hardened spec through the engine,
/// checks every hardening field as the daemon reports it, and removes everything.
#[tokio::test]
#[ignore = "needs a Docker daemon, and pulls an image from a registry"]
async fn engine_integration_hardened_container() {
    let e = match Engine::connect() {
        Ok(e) => e,
        Err(err) => return eprintln!("no Docker: {err}"),
    };
    let st = e.available().await;
    if !st.available {
        return eprintln!("Docker isn't reachable: {}", st.error);
    }
    e.pull(BUSYBOX).await.unwrap();
    let net_name = format!("wittyplay-it-{}", &new_secret()[..8]);
    let n = e.ensure_network(&NetworkSpec { name: net_name.clone(), internal: true }).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game.iso");
    let saves = dir.path().join("saves");
    let prog = dir.path().join("emulator");
    for d in [&saves, &prog] {
        std::fs::create_dir(d).unwrap();
    }
    std::fs::write(&rom, "x").unwrap();
    let sid = new_secret()[..32].to_string();
    let spec = build(Request {
        session_id: sid.clone(),
        user_id: 1,
        emulator: "busybox".into(),
        image: BUSYBOX.into(),
        rom: rom.to_string_lossy().into(),
        save_dir: saves.to_string_lossy().into(),
        program_dir: prog.to_string_lossy().into(),
        app_image: true,
        cmd: vec!["sleep".into(), "300".into()],
        stream: "kasmvnc".into(),
        kasm_token: new_secret(),
        rtp_host: "127.0.0.1".into(),
        rtp_audio: 40002,
        input_token: new_secret(),
        network: n.name.clone(),
        limits: crate::Limits { memory_mb: 128, cpus: 0.5, pids: 64, ..Default::default() },
        ..Request::default()
    })
    .unwrap();
    let id = e.create(&spec).await.unwrap();
    async {
        e.start(&id).await.unwrap();
        let info = e.inspect(&id).await.unwrap();
        assert!(info.running && info.labels[LABEL_MANAGED] == "true" && info.labels[crate::LABEL_SESSION] == sid, "inspect: {info:?}");
        // The daemon's own view of the hardening.
        let raw = e.raw_inspect(&id).await.unwrap();
        let (hc, cfg) = (&raw["HostConfig"], &raw["Config"]);
        assert_eq!(cfg["User"], "1000:1000");
        assert_eq!(hc["ReadonlyRootfs"], true);
        assert_eq!(hc["CapDrop"], json!(["ALL"]));
        assert!(hc["CapAdd"].is_null() || hc["CapAdd"] == json!([]));
        assert!(hc["SecurityOpt"].as_array().unwrap().iter().any(|o| o == "no-new-privileges:true"));
        assert_eq!(hc["Privileged"], false);
        assert_eq!(hc["PidsLimit"], 64);
        assert_eq!(hc["Memory"], 128 << 20);
        assert_eq!(hc["MemorySwap"], 128 << 20);
        assert_eq!(hc["NanoCpus"], 500_000_000i64);
        assert_eq!(hc["NetworkMode"], n.name.as_str());
        assert!(hc["Tmpfs"]["/tmp"].as_str().unwrap().contains("noexec"));
        let app = hc["Tmpfs"]["/run/app"].as_str().unwrap();
        assert!(app.contains("exec") && app.contains("nosuid") && app.contains("nodev"));
        assert!(hc["PortBindings"].is_null() || hc["PortBindings"].as_object().is_some_and(|m| m.is_empty()));
        assert!(e.logs(&id, 10).await.is_ok());
    }
    .await;
    let _ = e.stop(&id, Duration::from_secs(1)).await;
    e.remove(&id).await.unwrap();
    let left = e.list(&[(crate::LABEL_SESSION.to_string(), sid)].into()).await.unwrap();
    let _ = e.remove_network(&n.id).await;
    assert!(left.is_empty(), "{} containers left behind", left.len());
}
