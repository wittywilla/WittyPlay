// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The one way out to the network: [`Net`], one HTTP client the whole module shares ([`shared`]).
//! It answers the metadata crate's [`Http`] (sources, logos, pictures), the cores crate's [`Fetch`]
//! (a core to install, a custom core from an address) and the emulators crate's [`Fetcher`] (an
//! emulator to install), so a connection pool, a proxy and a rule about who may be reached exist
//! once.
//!
//! The host sets `HTTPS_PROXY`/`HTTP_PROXY` and only lets the manifest's `network` hosts through
//! it. With a proxy named, which machines may be reached is the proxy's to say; without one, a name
//! is only connected to when it resolved to public internet addresses (a name can resolve to
//! anything, so the check is made on what it resolved to, at the moment of connecting). Redirects
//! are followed here, one at a time: each must be a web address, and the caller is asked before it
//! is followed. Errors never repeat an address, which can hold a login.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use wittyplay_cores::{Fetch, FetchError, FetchRequest, Fetched};
use wittyplay_emulators::install::{FetchRequest as EmulatorRequest, FetchResponse, Fetcher};
use wittyplay_meta::{Ctx, Http, Request, Response};

/// How long one request may take when its call has no deadline of its own.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);

/// Most redirects followed; each one is checked to be a web address, and shown to the caller.
const MAX_REDIRECTS: usize = 5;

/// The one client.
pub struct Net {
    agent: ureq::Agent,
}

static SHARED: OnceLock<Arc<Net>> = OnceLock::new();

/// The client every part of the module uses, made the first time it is asked for.
pub fn shared() -> Arc<Net> {
    SHARED.get_or_init(Net::new).clone()
}

impl Net {
    fn new() -> Arc<Net> {
        // ring is the only TLS provider (aws-lc is left out of the build); installing it twice is harmless.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = Config::builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(wittyplay_meta::client::USER_AGENT.to_string())
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::new(), PublicOnly(DefaultResolver::default()));
        Arc::new(Net { agent })
    }
}

/// Says an address is a web address: http or https, with a name, and no sign-in in it.
pub fn is_web_address(url: &str) -> bool {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    match rest {
        Some(r) => {
            let host = r.split(['/', '?', '#']).next().unwrap_or("");
            !host.is_empty() && !host.contains('@')
        }
        None => false,
    }
}

/// Says an address can't be reached from the internet.
pub fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => private_v4(v),
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(m) => private_v4(m),
            None => private_v6(v),
        },
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // carrier-grade NAT
        || o[0] == 0
}

fn private_v6(ip: Ipv6Addr) -> bool {
    ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_multicast() || ip.is_unspecified()
}

/// Keeps a name's addresses to the public ones (unless a proxy is named: it decides then).
#[derive(Debug)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        if config.proxy().is_some() {
            return Ok(all);
        }
        let mut out = self.empty();
        for a in all.iter().filter(|a| !private_ip(a.ip())) {
            out.push(*a);
        }
        if out.is_empty() {
            return Err(ureq::Error::Io(std::io::Error::other("not on the internet")));
        }
        Ok(out)
    }
}

/// Resolves a `Location` against the address it came from.
fn join(base: &str, loc: &str) -> Option<String> {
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

/// The host part of an address, lower case.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase()
}

/// An error from the transport may name the address, which can hold a login: only its kind stays.
fn strip_address(e: &str) -> String {
    match e.find("://") {
        Some(_) => "the site did not answer".to_string(),
        None => e.to_string(),
    }
}

/// What one trip to an address is.
struct Trip<'a> {
    method: &'a str,
    url: &'a str,
    headers: &'a [(String, String)],
    body: &'a [u8],
    /// When the whole trip must be over.
    deadline: Option<Instant>,
    /// The longest a body may sit with nothing arriving.
    idle: Option<Duration>,
}

/// Why a trip ended without an answer.
#[derive(Debug, PartialEq, Eq)]
enum Stop {
    /// The caller refused a redirect, in its own words.
    Refused(String),
    /// More redirects than are followed.
    TooMany,
    /// Anything else, in words that name no address.
    Other(String),
}

/// What a redirect does to the next request: a POST answered 301, 302 or 303 is asked again as a GET
/// with no body; 307 and 308 ask again as they were.
fn next_method(method: &str, status: u16) -> (&'static str, bool) {
    if method.eq_ignore_ascii_case("POST") && !matches!(status, 307 | 308) {
        ("GET", false)
    } else if method.eq_ignore_ascii_case("POST") {
        ("POST", true)
    } else {
        ("GET", false)
    }
}

/// Whether a header must not follow a redirect to another site.
fn stays_home(name: &str) -> bool {
    ["authorization", "cookie", "proxy-authorization"].iter().any(|h| name.eq_ignore_ascii_case(h))
}

impl Net {
    /// Goes to an address and follows redirects by hand. `stop` says whether the call was called
    /// off (checked before each request); `allow` is asked about each redirect before it is followed,
    /// with the number of requests made so far.
    fn go(
        &self,
        trip: &Trip<'_>,
        stop: &dyn Fn() -> Option<String>,
        allow: &mut dyn FnMut(&str, usize) -> Result<(), String>,
    ) -> Result<(String, ureq::http::Response<ureq::Body>), Stop> {
        let mut url = trip.url.to_string();
        let mut method = trip.method;
        let mut body = trip.body;
        let mut headers = trip.headers.to_vec();
        let mut sent = 0usize;
        loop {
            if let Some(e) = stop() {
                return Err(Stop::Other(e));
            }
            if !is_web_address(&url) {
                return Err(Stop::Other("not a web address".into()));
            }
            sent += 1;
            let mut b = ureq::http::Request::builder().method(method).uri(&url);
            for (n, v) in &headers {
                b = b.header(n, v);
            }
            let r = b.body(body.to_vec()).map_err(|_| Stop::Other("the request can't be made".into()))?;
            let left = trip.deadline.map(|d| d.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
            let idle = trip.idle.map(|d| d.max(Duration::from_millis(1)));
            let r = self.agent.configure_request(r).timeout_global(left).timeout_recv_body(idle).build();
            let res = self.agent.run(r).map_err(|e| Stop::Other(strip_address(&e.to_string())))?;
            let status = res.status().as_u16();
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                return Ok((url, res));
            }
            let loc = res.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("");
            let next = join(&url, loc).ok_or_else(|| Stop::Other("a redirect with nowhere to go".into()))?;
            drop(res);
            if sent > MAX_REDIRECTS {
                return Err(Stop::TooMany);
            }
            if !is_web_address(&next) {
                return Err(Stop::Other("not a web address".into()));
            }
            allow(&next, sent).map_err(Stop::Refused)?;
            if host_of(&url) != host_of(&next) {
                headers.retain(|(n, _)| !stays_home(n));
            }
            let (m, keep) = next_method(method, status);
            if !keep {
                body = &[];
                headers.retain(|(n, _)| !n.eq_ignore_ascii_case("content-type") && !n.eq_ignore_ascii_case("content-length"));
            }
            method = m;
            url = next;
        }
    }
}

impl Http for Net {
    fn send(&self, ctx: &Ctx, req: &Request, max_body: usize) -> Result<Response, String> {
        let method = if req.method.eq_ignore_ascii_case("POST") { "POST" } else { "GET" };
        let deadline = Instant::now() + ctx.remaining().unwrap_or(DEFAULT_TIMEOUT);
        let trip = Trip { method, url: &req.url, headers: &req.headers, body: &req.body, deadline: Some(deadline), idle: None };
        let (_, res) = self.go(&trip, &|| ctx.err().map(|e| e.to_string()), &mut |_, _| Ok(())).map_err(|s| match s {
            Stop::Refused(m) | Stop::Other(m) => m,
            Stop::TooMany => "too many redirects".to_string(),
        })?;
        let status = res.status().as_u16();
        let headers = res.headers().iter().map(|(n, v)| (n.as_str().to_string(), v.to_str().unwrap_or("").to_string())).collect();
        let mut body = Vec::new();
        // One byte more than the cap would show a body that was cut; the rest is dropped.
        res.into_body()
            .into_reader()
            .take(max_body as u64)
            .read_to_end(&mut body)
            .map_err(|_| "the answer couldn't be read".to_string())?;
        Ok(Response { status, headers, body })
    }
}

impl Fetch for Net {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        let trip = Trip {
            method: "GET",
            url: req.url,
            headers: &[],
            body: &[],
            deadline: req.timeout.map(|t| Instant::now() + t),
            idle: req.idle,
        };
        let (final_url, res) = self.go(&trip, &|| None, &mut |next, sent| (req.redirect)(next, sent)).map_err(|s| match s {
            Stop::Refused(m) => FetchError::Refused(m),
            Stop::TooMany => FetchError::Refused("That address sent the request round too many times.".into()),
            Stop::Other(m) => FetchError::Other(m),
        })?;
        let status = res.status().as_u16();
        let content_length = res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        Ok(Fetched { status, final_url, content_length, body: Box::new(res.into_body().into_reader()) })
    }
}

impl Fetcher for Net {
    fn get(&self, req: &EmulatorRequest) -> wittyplay_emulators::Result<FetchResponse> {
        let mut headers = Vec::new();
        if let Some(from) = req.range_from {
            headers.push(("Range".to_string(), format!("bytes={from}-")));
        }
        let trip =
            Trip { method: "GET", url: &req.url, headers: &headers, body: &[], deadline: Some(Instant::now() + req.timeout), idle: None };
        let allow =
            &mut |next: &str, sent: usize| wittyplay_emulators::install::check_redirect(next, &req.hosts, sent).map_err(|e| e.to_string());
        let (final_url, res) = self.go(&trip, &|| None, allow).map_err(|s| match s {
            Stop::Refused(m) | Stop::Other(m) => wittyplay_emulators::Error::msg(m),
            Stop::TooMany => wittyplay_emulators::Error::msg("the download redirected too many times"),
        })?;
        let status = res.status().as_u16();
        let text = |n: &str| res.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        let content_length = text("content-length").and_then(|v| v.parse().ok());
        let content_range = text("content-range");
        Ok(FetchResponse {
            status,
            reason: wittyplay_meta::http::reason(status).to_string(),
            content_length,
            content_range,
            final_url,
            body: Box::new(res.into_body().into_reader()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only http and https addresses with a name and no sign-in are web addresses.
    #[test]
    fn web_addresses_only() {
        assert!(is_web_address("https://thumbnails.libretro.com/a.png"));
        assert!(is_web_address("http://example.org"));
        assert!(!is_web_address("file:///etc/passwd"));
        assert!(!is_web_address("https://user:pw@example.org/"));
        assert!(!is_web_address("https:///nothing"));
        assert!(!is_web_address("ftp://example.org/a"));
    }

    /// What isn't on the internet isn't reached; what is, is.
    #[test]
    fn private_addresses_are_refused() {
        for a in
            ["127.0.0.1", "10.1.2.3", "192.168.0.9", "169.254.1.1", "100.64.0.1", "0.0.0.0", "::1", "fc00::1", "fe80::1", "::ffff:10.0.0.1"]
        {
            assert!(private_ip(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "1.1.1.1", "2606:4700::1111"] {
            assert!(!private_ip(a.parse().unwrap()), "{a}");
        }
    }

    /// A redirect's `Location` is joined to where it came from.
    #[test]
    fn locations_are_joined() {
        assert_eq!(join("https://a.example/x/y.zip", "https://b.example/z").as_deref(), Some("https://b.example/z"));
        assert_eq!(join("https://a.example/x/y.zip", "/z").as_deref(), Some("https://a.example/z"));
        assert_eq!(join("https://a.example/x/y.zip", "z").as_deref(), Some("https://a.example/x/z"));
        assert_eq!(join("https://a.example/x/y.zip", "//c.example/q").as_deref(), Some("https://c.example/q"));
        assert_eq!(join("https://a.example/x/y.zip", ""), None, "a redirect with no place to go");
    }

    /// An error that names an address says only that the site did not answer.
    #[test]
    fn errors_name_no_address() {
        assert_eq!(strip_address("connection failed: https://user:pw@example.org/a?k=1"), "the site did not answer");
        assert_eq!(strip_address("timed out reading response"), "timed out reading response");
    }

    /// A redirect asks a POST again as a GET unless it is 307 or 308, and keeps a login at home.
    #[test]
    fn redirects_keep_what_they_may() {
        assert_eq!(next_method("POST", 302), ("GET", false));
        assert_eq!(next_method("POST", 303), ("GET", false));
        assert_eq!(next_method("POST", 307), ("POST", true));
        assert_eq!(next_method("POST", 308), ("POST", true));
        assert_eq!(next_method("GET", 301), ("GET", false));
        assert!(stays_home("Authorization") && stays_home("cookie") && !stays_home("Range"));
        assert_ne!(host_of("https://A.example/x"), host_of("https://b.example/x"));
        assert_eq!(host_of("https://A.example:8080/x?q=1"), "a.example:8080");
    }

    /// Without a deadline of its own a call gets the default, an address that isn't a web address is
    /// refused before anything is sent, and a call called off sends nothing.
    #[test]
    fn calls_are_checked_before_they_go() {
        let net = shared();
        assert!(Arc::ptr_eq(&net, &shared()), "one client for the whole module");
        let ctx = Ctx::background();
        assert_eq!(net.send(&ctx, &Request::get("file:///etc/passwd"), 10).unwrap_err(), "not a web address");
        assert_eq!(net.send(&ctx, &Request::get("https://user:pw@example.org/"), 10).unwrap_err(), "not a web address");
        ctx.cancel();
        assert_eq!(net.send(&ctx, &Request::get("https://example.org/"), 10).unwrap_err(), "context canceled");
        let refused = Fetch::get(&*net, &FetchRequest { url: "ftp://example.org/a", timeout: None, idle: None, redirect: &|_, _| Ok(()) });
        assert!(matches!(refused, Err(FetchError::Other(m)) if m == "not a web address"));
        let emu = Fetcher::get(
            &*net,
            &EmulatorRequest { url: "ftp://example.org/a".into(), range_from: Some(5), hosts: vec![], timeout: Duration::from_secs(1) },
        );
        assert_eq!(emu.err().map(|e| e.to_string()).as_deref(), Some("not a web address"));
    }
}
