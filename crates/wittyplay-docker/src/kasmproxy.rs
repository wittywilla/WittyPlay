// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The only way to a container's KasmVNC: a reverse proxy that lets a request through only with that session's
//! ticket in its path, and adds the container's own per-session password on the way in. The container's port is
//! never published beyond 127.0.0.1, and the browser never learns the password.
//!
//! Why the ticket is in the path, and is the whole of the way in. The desktop's page and its scripts come from
//! inside the container, and a container is treated as something that may have been taken over. So that page
//! must never run as one of the server's own: it's shown in a sandboxed frame with an origin of its own
//! ([`SANDBOX_POLICY`]), where it can't read the app's storage or ask the server anything as the person signed
//! in. A browser sends no sign-in cookie from such a frame, so the page's own requests, and its WebSocket,
//! can't be told apart by who is signed in. They're told apart by the address: a random 256-bit ticket made for
//! one session, given only to the person who started it, and gone when the game ends.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::Incoming;
use hyper::header::{HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use regex::Regex;

use crate::Error;

/// The content policy every answer from a desktop carries, whatever the container sent: its own scripts and its
/// own connection, in a sandbox without the server's origin. A frame that shows it sets the same sandbox.
pub const SANDBOX_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
connect-src 'self'; font-src 'self' data:; media-src 'self' blob:; worker-src 'self' blob:; object-src 'none'; \
base-uri 'none'; form-action 'none'; frame-ancestors 'self'; sandbox allow-scripts allow-pointer-lock";

const KASM_USER: &str = "wittyplay";

/// The body of an answer.
pub type Body = BoxBody<Bytes, Box<dyn std::error::Error + Send + Sync>>;

struct Target {
    authority: String,
    password: String,
    ticket: String,
    expires: Instant,
}

/// Makes desktops reachable, by session and ticket.
#[derive(Default)]
pub struct KasmProxy {
    targets: Mutex<HashMap<String, Arc<Target>>>,
}

/// Makes a random secret, 32 bytes as hex.
pub fn new_secret() -> String {
    let mut b = [0u8; 32];
    // The system's randomness is gone; nothing is safe to hand out.
    getrandom::fill(&mut b).expect("the system's random numbers are unavailable");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// What the proxy adds, for a test or a health check.
pub fn basic_auth_header(password: &str) -> String {
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{KASM_USER}:{password}")))
}

/// A published KasmVNC port on this machine.
pub fn loopback_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Says a host is loopback or a private address: where a container can be.
fn is_private(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a.is_loopback() || a.is_private(),
        Ok(IpAddr::V6(a)) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => false,
    }
}

fn bad_addr() -> Error {
    Error::msg("bad KasmVNC address")
}

impl KasmProxy {
    fn targets(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Target>>> {
        self.targets.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes a session reachable through the proxy. `upstream` is the container's KasmVNC (`http://host:port`):
    /// its address on WittyPlay's network, or 127.0.0.1 and its published port. `password` is the secret the
    /// container was started with. It returns the ticket for the browser. Only plain HTTP is spoken to a
    /// container: KasmVNC's port inside WittyPlay's own network has no TLS.
    pub fn register(&self, session: &str, upstream: &str, password: &str, ttl: Duration) -> Result<String, Error> {
        let uri: Uri = upstream.parse().map_err(|_| bad_addr())?;
        if uri.scheme_str() != Some("http") {
            return Err(bad_addr());
        }
        let host = uri.host().ok_or_else(bad_addr)?;
        if !is_private(host) {
            return Err(Error::msg("KasmVNC is only ever reached on loopback or WittyPlay's own network"));
        }
        if password.len() < 32 {
            return Err(Error::msg("KasmVNC needs a per-session secret"));
        }
        let authority = uri.authority().map(|a| a.as_str().to_string()).ok_or_else(bad_addr)?;
        let authority = if uri.port().is_none() { format!("{authority}:80") } else { authority };
        let t = Target { authority, password: password.to_string(), ticket: new_secret(), expires: Instant::now() + ttl };
        let ticket = t.ticket.clone();
        self.targets().insert(session.to_string(), Arc::new(t));
        Ok(ticket)
    }

    /// Closes a session's way in.
    pub fn forget(&self, session: &str) {
        self.targets().remove(session);
    }

    /// A session's ticket, for the server to hand to the person playing.
    pub fn ticket(&self, session: &str) -> Option<String> {
        let g = self.targets();
        let t = g.get(session)?;
        if Instant::now() > t.expires { None } else { Some(t.ticket.clone()) }
    }

    /// Where a session's desktop is, for a relay that isn't this proxy's own HTTP (a WebSocket the module carries
    /// message by message): its `host:port` and the password to give it. Only for the ticket the session was given,
    /// compared in constant time; anything else is `None`, as is a ticket that ran out.
    pub fn upstream(&self, session: &str, ticket: &str) -> Option<(String, String)> {
        let t = self.targets().get(session).cloned()?;
        let ok = constant_time_eq(ticket.as_bytes(), t.ticket.as_bytes());
        (ok && Instant::now() <= t.expires).then(|| (t.authority.clone(), t.password.clone()))
    }

    /// Where a session's desktop is, on the module's own routes: the session, then its ticket.
    pub fn path(&self, session: &str) -> Option<String> {
        self.ticket(session).map(|t| format!("/kasm/{session}/{t}/"))
    }

    /// Serves `/<session>/<ticket>/...`: the prefix (such as `/kasm`) is stripped by the caller. Anything without
    /// the session's ticket gets the same "not found" a session that doesn't exist gets.
    pub async fn serve(&self, req: Request<Incoming>) -> Response<Body> {
        if req.method() != Method::GET && req.method() != Method::HEAD {
            return none();
        }
        let path = req.uri().path().to_string();
        let trimmed = path.strip_prefix('/').unwrap_or(&path);
        let (session, rest) = trimmed.split_once('/').unwrap_or((trimmed, ""));
        let (given, rest) = rest.split_once('/').unwrap_or((rest, ""));
        let t = self.targets().get(session).cloned();
        // Compared in constant time even when there's no such session, so the answer's timing says nothing about
        // which sessions exist.
        let zeros = "0".repeat(64);
        let want = t.as_ref().map(|t| t.ticket.as_str()).unwrap_or(&zeros);
        let ok = constant_time_eq(given.as_bytes(), want.as_bytes());
        let t = match t {
            Some(t) if ok && Instant::now() <= t.expires => t,
            _ => return none(),
        };
        match proxy(&t, session, rest, req).await {
            Ok(r) => r,
            Err(_) => bad_gateway(),
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn set_common(h: &mut HeaderMap) {
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("content-security-policy", HeaderValue::from_static(SANDBOX_POLICY));
}

fn plain(status: StatusCode, text: &'static str) -> Response<Body> {
    let mut r = Response::new(Full::new(Bytes::from_static(text.as_bytes())).map_err(|e| match e {}).boxed());
    *r.status_mut() = status;
    r.headers_mut().insert("content-type", HeaderValue::from_static("text/plain; charset=utf-8"));
    r.headers_mut().insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    r
}

/// An answer of this proxy's own; one from a container gets the same headers on its way out.
fn none() -> Response<Body> {
    let mut r = plain(StatusCode::NOT_FOUND, "not found\n");
    set_common(r.headers_mut());
    r
}

fn bad_gateway() -> Response<Body> {
    let mut r = plain(StatusCode::BAD_GATEWAY, "the emulator's desktop isn't answering\n");
    r.headers_mut().insert("content-security-policy", HeaderValue::from_static(SANDBOX_POLICY));
    r
}

static HAS_SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*:").unwrap());

/// Where a redirect from a desktop goes: within this session's address, or nowhere.
fn rewrite_location(loc: &str, session: &str, ticket: &str) -> Option<String> {
    if loc.starts_with('/') && !loc.starts_with("//") {
        return Some(format!("/kasm/{session}/{ticket}{loc}"));
    }
    let bad_escape = loc
        .char_indices()
        .any(|(i, c)| c == '%' && !loc.get(i + 1..i + 3).is_some_and(|h| h.len() == 2 && h.bytes().all(|b| b.is_ascii_hexdigit())));
    if loc.starts_with("//") || HAS_SCHEME.is_match(loc) || loc.chars().any(|c| c.is_control()) || bad_escape {
        return None; // never anywhere else
    }
    Some(loc.to_string())
}

fn is_upgrade(h: &HeaderMap) -> bool {
    h.get_all("connection").iter().any(|v| v.to_str().is_ok_and(|s| s.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade"))))
        && h.contains_key("upgrade")
}

const HOP: [&str; 8] =
    ["connection", "proxy-connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding"];

fn strip_hop(h: &mut HeaderMap, keep_upgrade: bool) {
    let named: Vec<String> = h
        .get_all("connection")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(',').map(|t| t.trim().to_ascii_lowercase()).collect::<Vec<_>>())
        .collect();
    for n in HOP {
        h.remove(n);
    }
    for n in named {
        if keep_upgrade && n == "upgrade" {
            continue;
        }
        if let Ok(name) = HeaderName::from_bytes(n.as_bytes()) {
            h.remove(name);
        }
    }
    if !keep_upgrade {
        h.remove("upgrade");
    }
}

async fn proxy(t: &Target, session: &str, rest: &str, mut req: Request<Incoming>) -> Result<Response<Body>, Error> {
    let upgrade = is_upgrade(req.headers());
    let upgrade_value = req.headers().get("upgrade").cloned();
    let client_upgrade = if upgrade { Some(hyper::upgrade::on(&mut req)) } else { None };
    let (parts, _body) = req.into_parts();
    // Nothing of the browser's own reaches the container but the request itself.
    let mut headers = parts.headers;
    headers.remove("cookie");
    headers.remove("authorization");
    let drop: Vec<HeaderName> = headers
        .keys()
        .filter(|k| {
            let k = k.as_str();
            k.starts_with("x-witty") || k.starts_with("x-forwarded")
        })
        .cloned()
        .collect();
    for k in drop {
        headers.remove(k);
    }
    strip_hop(&mut headers, upgrade);
    if upgrade {
        headers.insert("connection", HeaderValue::from_static("Upgrade"));
        if let Some(v) = upgrade_value {
            headers.insert("upgrade", v);
        }
    }
    headers.insert("host", HeaderValue::from_str(&t.authority).map_err(|_| bad_addr())?);
    headers.insert("authorization", HeaderValue::from_str(&basic_auth_header(&t.password)).map_err(|_| bad_addr())?);

    let target = match parts.uri.query() {
        Some(q) => format!("/{rest}?{q}"),
        None => format!("/{rest}"),
    };
    let mut up = Request::builder().method(parts.method).uri(target).version(hyper::Version::HTTP_11);
    *up.headers_mut().ok_or_else(bad_addr)? = headers;
    let up = up.body(Empty::<Bytes>::new()).map_err(|_| bad_addr())?;

    let stream = tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect(&t.authority))
        .await
        .map_err(|_| Error::msg("timed out"))??;
    let _ = stream.set_nodelay(true);
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| Error::msg(e.to_string()))?;
    tokio::spawn(async move {
        let _ = conn.with_upgrades().await;
    });
    let mut resp = send.send_request(up).await.map_err(|e| Error::msg(e.to_string()))?;

    let switching = resp.status() == StatusCode::SWITCHING_PROTOCOLS;
    let upstream_upgrade = if switching { Some(hyper::upgrade::on(&mut resp)) } else { None };
    let (mut rparts, rbody) = resp.into_parts();
    let h = &mut rparts.headers;
    // KasmVNC must never be able to ask the browser for its password.
    h.remove("www-authenticate");
    h.remove("set-cookie");
    // The container doesn't choose how its own page is boxed in.
    h.insert("content-security-policy", HeaderValue::from_static(SANDBOX_POLICY));
    h.remove("content-security-policy-report-only");
    h.remove("access-control-allow-origin");
    h.remove("access-control-allow-credentials");
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    // A redirect within the desktop stays within this session's address.
    if let Some(loc) = h.get("location").and_then(|v| v.to_str().ok()).map(str::to_string) {
        if loc.is_empty() {
            // nothing to rewrite
        } else {
            match rewrite_location(&loc, session, &t.ticket).and_then(|l| HeaderValue::from_str(&l).ok()) {
                Some(v) => {
                    h.insert("location", v);
                }
                None => {
                    h.remove("location");
                }
            }
        }
    }
    if let (Some(c), Some(u)) = (client_upgrade, upstream_upgrade) {
        tokio::spawn(async move {
            if let (Ok(c), Ok(u)) = (c.await, u.await) {
                let (mut c, mut u) = (TokioIo::new(c), TokioIo::new(u));
                let _ = tokio::io::copy_bidirectional(&mut c, &mut u).await;
            }
        });
        let mut r = Response::from_parts(rparts, Empty::<Bytes>::new().map_err(|e| match e {}).boxed());
        r.headers_mut().remove("content-length");
        return Ok(r);
    }
    Ok(Response::from_parts(rparts, rbody.map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>).boxed()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::service::service_fn;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    #[derive(Default, Clone, Debug)]
    struct Seen {
        auth: String,
        cookie: String,
        path: String,
        query: String,
        witty: String,
    }

    async fn upstream(seen: Arc<Mutex<Seen>>) -> std::net::SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((s, _)) = l.accept().await else { return };
                let seen = seen.clone();
                tokio::spawn(async move {
                    let svc = service_fn(move |r: Request<Incoming>| {
                        let seen = seen.clone();
                        async move {
                            let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                            *seen.lock().unwrap() = Seen {
                                auth: h("authorization"),
                                cookie: h("cookie"),
                                path: r.uri().path().to_string(),
                                query: r.uri().query().unwrap_or("").to_string(),
                                witty: h("x-witty-user"),
                            };
                            // A container that has been taken over tries what it can on the browser.
                            let mut b = Response::builder()
                                .header("WWW-Authenticate", "Basic realm=\"kasm\"")
                                .header("Content-Security-Policy", "script-src *")
                                .header("Access-Control-Allow-Origin", "*")
                                .header("Set-Cookie", "wms_session=stolen; Path=/");
                            b = match r.uri().path() {
                                "/go" => b.status(302).header("Location", "/vnc.html"),
                                "/away" => b.status(302).header("Location", "https://example.org/phish"),
                                _ => b.status(200),
                            };
                            Ok::<_, std::convert::Infallible>(b.body(Full::new(Bytes::from_static(b"desktop"))).unwrap())
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(s), svc).await;
                });
            }
        });
        addr
    }

    /// A front for the proxy under `/kasm`, as the module has it.
    async fn front(p: Arc<KasmProxy>) -> std::net::SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((s, _)) = l.accept().await else { return };
                let p = p.clone();
                tokio::spawn(async move {
                    let svc = service_fn(move |r: Request<Incoming>| {
                        let p = p.clone();
                        async move {
                            let (mut parts, body) = r.into_parts();
                            let pq = parts.uri.path_and_query().map(|x| x.as_str()).unwrap_or("/").to_string();
                            let r = match pq.strip_prefix("/kasm") {
                                Some(rest) if rest.starts_with('/') => {
                                    parts.uri = rest.parse().unwrap();
                                    p.serve(Request::from_parts(parts, body)).await
                                }
                                _ => none(),
                            };
                            Ok::<_, std::convert::Infallible>(r)
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(s), svc).await;
                });
            }
        });
        addr
    }

    struct Reply {
        status: u16,
        headers: Vec<(String, String)>,
    }

    impl Reply {
        fn header(&self, n: &str) -> Option<&str> {
            self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.as_str())
        }
        fn all(&self, n: &str) -> Vec<&str> {
            self.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.as_str()).collect()
        }
    }

    async fn call(addr: std::net::SocketAddr, method: &str, path: &str, hdr: &[(&str, &str)]) -> Reply {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n");
        for (k, v) in hdr {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).await.unwrap();
        let text = String::from_utf8_lossy(&out).to_string();
        let head = text.split("\r\n\r\n").next().unwrap();
        let mut lines = head.split("\r\n");
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let headers = lines.filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Reply { status, headers }
    }

    #[tokio::test]
    async fn kasm_proxy_enforces_auth() {
        let password = new_secret();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let up = upstream(seen.clone()).await;
        let p = Arc::new(KasmProxy::default());
        let up_url = format!("http://{up}");
        let ticket = p.register("sess1", &up_url, &password, Duration::from_secs(3600)).unwrap();
        assert_eq!(ticket.len(), 64, "a ticket of {} characters", ticket.len());
        assert_eq!(p.path("sess1"), Some(format!("/kasm/sess1/{ticket}/")));
        let srv = front(p.clone()).await;

        let zeros = "0".repeat(64);
        let short = &ticket[..63];
        let cookie = format!("wittyplay_kasm={ticket}");
        let bad_pw = basic_auth_header(&password);
        // Without the ticket in the address there's nothing there, whatever else a request carries: not the
        // ticket as a parameter, a header or a cookie, and not the container's own password.
        let cases: Vec<(&str, Reply)> = vec![
            ("no ticket", call(srv, "GET", "/kasm/sess1/", &[]).await),
            ("a wrong ticket", call(srv, "GET", &format!("/kasm/sess1/{zeros}/"), &[]).await),
            ("a short ticket", call(srv, "GET", &format!("/kasm/sess1/{short}/"), &[]).await),
            ("the ticket as a query", call(srv, "GET", &format!("/kasm/sess1/?ticket={ticket}"), &[]).await),
            ("the ticket as a cookie", call(srv, "GET", "/kasm/sess1/", &[("Cookie", &cookie)]).await),
            ("the ticket as a header", call(srv, "GET", "/kasm/sess1/", &[("X-WittyPlay-Kasm-Ticket", &ticket)]).await),
            ("the container's password", call(srv, "GET", "/kasm/sess1/", &[("Authorization", &bad_pw)]).await),
            ("another session", call(srv, "GET", &format!("/kasm/other/{ticket}/"), &[]).await),
            ("no session", call(srv, "GET", "/kasm/", &[]).await),
            ("a write", call(srv, "POST", &format!("/kasm/sess1/{ticket}/api/x"), &[("Content-Length", "0")]).await),
        ];
        for (what, r) in &cases {
            assert_eq!(r.status, 404, "{what}: {}, want 404", r.status);
            assert!(r.header("content-security-policy").unwrap_or("").contains("sandbox"), "{what}: an answer without the sandbox");
        }
        assert_eq!(seen.lock().unwrap().path, "", "a refused request reached the container");

        let r = call(
            srv,
            "GET",
            &format!("/kasm/sess1/{ticket}/vnc.html?x=1"),
            &[("Cookie", "wms_session=secret"), ("Authorization", "Bearer mine"), ("X-Witty-User", "7")],
        )
        .await;
        assert_eq!(r.status, 200, "the right ticket: {}", r.status);
        let s = seen.lock().unwrap().clone();
        assert_eq!(s.auth, basic_auth_header(&password), "the container wasn't given its password: {:?}", s.auth);
        assert!(s.cookie.is_empty() && s.witty.is_empty(), "the browser's cookies or the server's headers reached the container");
        assert!(
            s.path == "/vnc.html" && s.query == "x=1" && !format!("{}{}", s.path, s.query).contains(&ticket),
            "upstream saw {:?} ? {:?}",
            s.path,
            s.query
        );
        // What the container sent to turn the browser against the server doesn't arrive.
        assert!(
            r.header("www-authenticate").is_none() && r.all("set-cookie").is_empty() && r.header("access-control-allow-origin").is_none(),
            "the container's headers reached the browser: {:?}",
            r.headers
        );
        let csp = r.all("content-security-policy");
        assert!(csp.len() == 1 && csp[0] == SANDBOX_POLICY, "the content policy: {csp:?}");
        // The sandbox gives scripts, and never the server's origin: a page from a container can't read the app's
        // storage or ask the server anything as the person signed in.
        let boxed = &SANDBOX_POLICY[SANDBOX_POLICY.find("sandbox").unwrap()..];
        assert!(
            boxed.contains("allow-scripts")
                && !boxed.contains("allow-same-origin")
                && !boxed.contains("allow-top-navigation")
                && !boxed.contains("allow-popups"),
            "the sandbox: {boxed:?}"
        );
        // Redirects stay within this session's address, or go nowhere.
        let go = call(srv, "GET", &format!("/kasm/sess1/{ticket}/go"), &[]).await;
        assert_eq!(
            go.header("location").map(str::to_string),
            Some(format!("/kasm/sess1/{ticket}/vnc.html")),
            "a redirect within the desktop"
        );
        let away = call(srv, "GET", &format!("/kasm/sess1/{ticket}/away"), &[]).await;
        assert!(away.header("location").is_none(), "a redirect to somewhere else: {:?}", away.header("location"));

        // Only loopback and private addresses can be a container; a session that's forgotten or has run out is
        // gone.
        assert!(
            p.register("x", "http://203.0.113.5:6901", &password, Duration::from_secs(3600)).is_err(),
            "a public address was accepted as a container"
        );
        assert!(p.register("x", &up_url, "short", Duration::from_secs(3600)).is_err(), "a short password was accepted");
        p.forget("sess1");
        let gone = call(srv, "GET", &format!("/kasm/sess1/{ticket}/"), &[]).await;
        assert_eq!(gone.status, 404, "after forgetting: {}", gone.status);
        let old = p.register("sess2", &up_url, &password, Duration::ZERO).unwrap();
        let expired = call(srv, "GET", &format!("/kasm/sess2/{old}/"), &[]).await;
        assert_eq!(expired.status, 404, "a ticket that has run out: {}", expired.status);
    }

    #[test]
    fn location_rewriting_and_privacy() {
        assert_eq!(rewrite_location("/a", "s", "t").as_deref(), Some("/kasm/s/t/a"));
        assert_eq!(rewrite_location("//evil/x", "s", "t"), None);
        assert_eq!(rewrite_location("https://x/y", "s", "t"), None);
        assert_eq!(rewrite_location("vnc.html", "s", "t").as_deref(), Some("vnc.html"));
        assert!(is_private("127.0.0.1") && is_private("172.30.0.2") && is_private("[::1]") && is_private("fd00::1"));
        assert!(!is_private("8.8.8.8") && !is_private("localhost") && !is_private("2001:db8::1"));
    }
}
