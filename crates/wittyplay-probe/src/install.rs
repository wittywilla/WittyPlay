// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `install`: fetches cores with the app's own installer (the `wittyplay-cores` crate), for
//! measuring on them. The installer is given a way out to the network that only reaches public
//! addresses and asks about each redirect, and a place to put a finished core that stands in for
//! the host's.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use wittyplay_core::internet::on_the_internet;
use wittyplay_cores::{Fetch, FetchError, FetchRequest, Fetched, Manager, NativeVerify};

use crate::flags::{Spec, parse};

const INSTALL_FLAGS: &[Spec] = &[Spec::text("cores-dir", "", "the folder for cores"), Spec::text("system", "", "the BIOS folder")];

/// Most redirects followed.
const MAX_REDIRECTS: usize = 5;

/// Says an address is a web address: http or https, with a name, and no sign-in in it.
pub fn is_web_address(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.contains('@')
}

/// Resolves a `Location` against the address it came from.
pub fn join(base: &str, loc: &str) -> Option<String> {
    if loc.is_empty() {
        return None;
    }
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Some(loc.to_string());
    }
    let (scheme, rest) = base.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    if loc.starts_with("//") {
        return Some(format!("{scheme}:{loc}"));
    }
    if loc.starts_with('/') {
        return Some(format!("{scheme}://{host}{loc}"));
    }
    let dir = rest.split(['?', '#']).next()?.rsplit_once('/').map_or("", |(d, _)| d);
    Some(format!("{scheme}://{dir}/{loc}"))
}

/// An error from the transport may name the address, which can hold a login: only its kind stays.
fn strip_address(e: &str) -> String {
    if e.contains("://") { "the site did not answer".to_string() } else { e.to_string() }
}

/// Keeps a name's addresses to the public ones, when asked to: a name can resolve to anything, so
/// the check is made on what it resolved to, at the moment of connecting.
#[derive(Debug)]
struct Guard {
    inner: DefaultResolver,
    public_only: bool,
}

impl Resolver for Guard {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.inner.resolve(uri, config, timeout)?;
        if !self.public_only || config.proxy().is_some() {
            return Ok(all);
        }
        let mut out = self.empty();
        for a in all.iter().filter(|a| on_the_internet(a.ip())) {
            out.push(*a);
        }
        if out.is_empty() {
            return Err(ureq::Error::Io(std::io::Error::other("not on the internet")));
        }
        Ok(out)
    }
}

/// The way out: one HTTP client that follows redirects by hand, asking before each.
pub struct Net {
    agent: ureq::Agent,
}

static SHARED: OnceLock<Arc<Net>> = OnceLock::new();

/// The client the installer uses, made the first time it is asked for.
pub fn shared() -> Arc<Net> {
    SHARED.get_or_init(|| Arc::new(Net::new(true))).clone()
}

impl Net {
    fn new(public_only: bool) -> Net {
        // ring is the only TLS provider (aws-lc is left out of the build); installing it twice is harmless.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = Config::builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent("wittyplay-probe".to_string())
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::new(), Guard { inner: DefaultResolver::default(), public_only });
        Net { agent }
    }
}

impl Fetch for Net {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        let deadline = req.timeout.map(|t| Instant::now() + t);
        let mut url = req.url.to_string();
        let mut sent = 0usize;
        loop {
            if !is_web_address(&url) {
                return Err(FetchError::Other("not a web address".into()));
            }
            sent += 1;
            let r = ureq::http::Request::builder()
                .method("GET")
                .uri(&url)
                .body(Vec::<u8>::new())
                .map_err(|_| FetchError::Other("the request can't be made".into()))?;
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
            let idle = req.idle.map(|d| d.max(Duration::from_millis(1)));
            let r = self.agent.configure_request(r).timeout_global(left).timeout_recv_body(idle).build();
            let res = self.agent.run(r).map_err(|e| FetchError::Other(strip_address(&e.to_string())))?;
            let status = res.status().as_u16();
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                let content_length = res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
                return Ok(Fetched { status, final_url: url, content_length, body: Box::new(res.into_body().into_reader()) });
            }
            let loc = res.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("");
            let next = join(&url, loc).ok_or_else(|| FetchError::Other("a redirect with nowhere to go".into()))?;
            drop(res);
            if sent > MAX_REDIRECTS {
                return Err(FetchError::Refused("That address sent the request round too many times.".into()));
            }
            if !is_web_address(&next) {
                return Err(FetchError::Other("not a web address".into()));
            }
            (req.redirect)(&next, sent).map_err(FetchError::Refused)?;
            url = next;
        }
    }
}

/// Where a finished core goes, as the host would put it: into the folder cores run from.
struct Place {
    dir: PathBuf,
}

impl NativeVerify for Place {
    fn verify(&self, file: &Path) -> Result<PathBuf, String> {
        let name = file.file_name().ok_or("the file has no name")?;
        let to = self.dir.join(name);
        if std::fs::rename(file, &to).is_err() {
            std::fs::copy(file, &to).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(file);
        }
        Ok(to)
    }
}

/// A manager that can install into `dir`, with what it downloads waiting in a folder of its own
/// inside it: the installer deletes what it finds there once the file is placed.
fn manager(dir: &Path, system: &str, net: Arc<Net>) -> Manager {
    let mut m = Manager::new(dir);
    m.data = Some(dir.join(".install"));
    m.extra = Some(Vec::new());
    m.system = (!system.is_empty()).then(|| PathBuf::from(system));
    m.fetch = Some(net);
    m.native = Some(Arc::new(Place { dir: dir.to_path_buf() }));
    m
}

/// Fetches cores.
pub fn install(args: &[String]) -> Result<(), String> {
    let p = parse("install", &[INSTALL_FLAGS], args)?;
    let dir = p.text("cores-dir");
    if dir.is_empty() {
        return Err("-cores-dir is needed".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
    let mgr = manager(Path::new(&dir), &p.text("system"), shared());
    let cancel = AtomicBool::new(false);
    for id in &p.args {
        if mgr.find(id).is_some() {
            println!("{id} is already here");
            continue;
        }
        match mgr.install(id, &cancel) {
            Err(e) => println!("{id} failed: {e}"),
            Ok(Some(c)) => println!("{id} installed: {}", c.path.display()),
            Ok(None) => println!("{id} installed: but it isn't to be found afterwards"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn only_plain_web_addresses_are_followed() {
        assert!(is_web_address("https://example.org/a?b#c"));
        assert!(is_web_address("http://example.org"));
        assert!(!is_web_address("ftp://example.org/"));
        assert!(!is_web_address("https://user:pw@example.org/"));
        assert!(!is_web_address("https:///nothing"));
        assert!(!is_web_address("example.org"));
    }

    #[test]
    fn a_location_is_read_against_the_address_it_came_from() {
        let base = "https://a.example/x/y?q=1";
        assert_eq!(join(base, "https://b.example/z").as_deref(), Some("https://b.example/z"));
        assert_eq!(join(base, "//b.example/z").as_deref(), Some("https://b.example/z"));
        assert_eq!(join(base, "/z").as_deref(), Some("https://a.example/z"));
        assert_eq!(join(base, "z").as_deref(), Some("https://a.example/x/z"));
        assert_eq!(join(base, ""), None);
        assert_eq!(join("nonsense", "z"), None);
    }

    #[test]
    fn an_error_never_repeats_an_address() {
        assert_eq!(strip_address("connecting to https://user:pw@x.example failed"), "the site did not answer");
        assert_eq!(strip_address("timed out"), "timed out");
    }

    #[test]
    fn a_finished_core_is_moved_to_the_folder_cores_run_from() {
        let dir = tempfile::tempdir().unwrap();
        let (run, stage) = (dir.path().join("run"), dir.path().join("stage"));
        std::fs::create_dir_all(&run).unwrap();
        std::fs::create_dir_all(&stage).unwrap();
        let file = stage.join("foo_libretro.so");
        std::fs::write(&file, b"core").unwrap();
        let got = Place { dir: run.clone() }.verify(&file).unwrap();
        assert_eq!(got, run.join("foo_libretro.so"));
        assert_eq!(std::fs::read(&got).unwrap(), b"core");
        assert!(!file.exists());
        assert!(Place { dir: run }.verify(Path::new("/")).is_err());
    }

    #[test]
    fn the_installer_stages_its_downloads_apart_from_where_cores_run() {
        let dir = tempfile::tempdir().unwrap();
        let m = manager(dir.path(), "", shared());
        assert_eq!(m.dir, dir.path());
        assert_ne!(m.data.as_deref(), Some(dir.path()), "or it would delete the core it placed");
        assert_eq!(m.extra, Some(Vec::new()));
        assert!(m.system.is_none() && m.fetch.is_some() && m.native.is_some());
        let m = manager(dir.path(), "/bios", shared());
        assert_eq!(m.system.as_deref(), Some(Path::new("/bios")));
    }

    #[test]
    fn the_command_needs_a_folder_and_says_what_it_found() {
        assert_eq!(install(&[]).unwrap_err(), "-cores-dir is needed");
        let dir = tempfile::tempdir().unwrap();
        // A name no build is listed for is told so, and the others go on.
        install(&["-cores-dir".into(), dir.path().to_string_lossy().into_owned(), "no-such-core".into()]).unwrap();
    }

    #[test]
    fn a_name_that_resolves_only_to_this_machine_is_not_reached() {
        let got = shared().get(&FetchRequest {
            url: "http://127.0.0.1:9/",
            timeout: Some(Duration::from_secs(5)),
            idle: None,
            redirect: &|_, _| Ok(()),
        });
        assert!(matches!(got, Err(FetchError::Other(_))), "the public-only client refuses a private address");
    }

    /// A server on this machine that sends `/a` to `/b`, `/loop` to itself, and says hello at `/b`.
    fn serve() -> (u16, std::thread::JoinHandle<()>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            for _ in 0..8 {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let reply = match path.as_str() {
                    "/a" => "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    "/loop" => "HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    _ => "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_string(),
                };
                let _ = s.write_all(reply.as_bytes());
            }
        });
        (port, h)
    }

    #[test]
    fn redirects_are_asked_about_one_at_a_time_and_a_refusal_stops_the_fetch() {
        let (port, _h) = serve();
        let net = Net::new(false);
        let seen = std::sync::Mutex::new(Vec::new());
        let ask = |to: &str, n: usize| -> Result<(), String> {
            seen.lock().unwrap().push((to.to_string(), n));
            Ok(())
        };
        let url = format!("http://127.0.0.1:{port}/a");
        let mut got =
            net.get(&FetchRequest { url: &url, timeout: Some(Duration::from_secs(10)), idle: None, redirect: &ask }).ok().unwrap();
        assert_eq!(got.status, 200);
        assert_eq!(got.final_url, format!("http://127.0.0.1:{port}/b"));
        let mut body = String::new();
        got.body.read_to_string(&mut body).unwrap();
        assert_eq!(body, "hello");
        assert_eq!(seen.lock().unwrap().as_slice(), &[(format!("http://127.0.0.1:{port}/b"), 1)]);

        let refuse = |_: &str, _: usize| -> Result<(), String> { Err("no thanks".into()) };
        let err =
            net.get(&FetchRequest { url: &url, timeout: Some(Duration::from_secs(10)), idle: None, redirect: &refuse }).err().unwrap();
        assert_eq!(err, FetchError::Refused("no thanks".into()));
    }

    #[test]
    fn a_redirect_that_goes_round_forever_is_given_up_on() {
        let (port, _h) = serve();
        let net = Net::new(false);
        let url = format!("http://127.0.0.1:{port}/loop");
        let err = net
            .get(&FetchRequest { url: &url, timeout: Some(Duration::from_secs(10)), idle: None, redirect: &|_, _| Ok(()) })
            .err()
            .unwrap();
        assert!(matches!(err, FetchError::Refused(_)), "{err:?}");
    }
}
