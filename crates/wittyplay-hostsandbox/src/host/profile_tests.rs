// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::platform::profile;

const TOOL: &str = "/usr/bin/sandbox-exec";
const HELPER_TEST: &str = "host::profile_tests::profile_helper";

fn cache_dir() -> String {
    Command::new("/usr/bin/getconf")
        .arg("DARWIN_USER_CACHE_DIR")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|d| Path::new(d).is_absolute())
        .unwrap_or_default()
}

/// The profile, run for real by sandbox-exec: the emulator can write in its save folder, and nowhere else, and
/// has no network. A folder's name can't add a rule of its own.
#[test]
fn profile_on_this_mac() {
    if !Path::new(TOOL).exists() {
        eprintln!("skipped: no sandbox-exec");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let app: PathBuf = dir.path().join("app\") (allow file-write* (subpath \"/");
    let saves = dir.path().join("saves");
    for d in [&app, &saves] {
        std::fs::create_dir_all(d).unwrap();
    }
    let elsewhere = dir.path().join("elsewhere"); // a folder of this test's own, outside the save folder
    let cache = cache_dir();
    let prof = profile(app.to_str().unwrap(), saves.to_str().unwrap(), &cache);

    // /bin/sh isn't in the emulator's folder, so even starting it must be refused...
    let refused = Command::new(TOOL).args(["-p", &prof, "/bin/sh", "-c", "true"]).status().unwrap();
    assert!(!refused.success(), "a program outside the emulator's folder started");

    // ...and with a program inside (this test's own, copied there), writing follows the rules.
    let helper = app.join("helper");
    std::fs::copy(std::env::current_exe().unwrap(), &helper).unwrap();
    let run = |env: (&str, String)| {
        Command::new(TOOL)
            .args(["-p", &prof])
            .arg(&helper)
            .args([HELPER_TEST, "--exact", "--nocapture", "--test-threads=1"])
            .env(env.0, env.1)
            .output()
            .unwrap()
    };
    let write = |p: &Path| {
        let o = run(("WP_PROFILE_WRITE", p.to_string_lossy().into_owned()));
        o.status.success() && String::from_utf8_lossy(&o.stdout).contains("wrote")
    };
    assert!(write(&saves.join("ok")), "writing in the save folder");
    assert!(!write(&elsewhere), "it wrote outside its save folder");

    // Network: a port bound on loopback, which some emulators need to start; no connection anywhere, on this
    // machine or off it.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let net = |mode: String| String::from_utf8_lossy(&run(("WP_PROFILE_NET", mode)).stdout).contains("net ok");
    assert!(net("bind".into()), "binding a UDP port on loopback was refused");
    assert!(!net(format!("dial {}", l.local_addr().unwrap())), "it connected to a service on this machine");
    assert!(!net("dial 1.1.1.1:443".into()), "it reached the internet");
    assert!(prof.contains("\\\""), "a quote in a folder's name wasn't escaped");
}

/// The program run inside the sandbox above.
#[test]
fn profile_helper() {
    if let Ok(mode) = std::env::var("WP_PROFILE_NET") {
        if mode == "bind" {
            if UdpSocket::bind("127.0.0.1:0").is_ok() {
                println!("net ok");
            }
        } else if let Some(addr) = mode.strip_prefix("dial ")
            && let Ok(a) = addr.parse()
            && TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok()
        {
            println!("net ok");
        }
        return;
    }
    let Ok(path) = std::env::var("WP_PROFILE_WRITE") else { return }; // run by profile_on_this_mac
    std::fs::write(path, "hi").unwrap();
    println!("wrote");
}
