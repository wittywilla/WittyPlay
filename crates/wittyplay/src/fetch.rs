// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Fetches what an administrator asks for by address: a core to install, or a custom core from an
//! address. It connects only to public internet addresses (a name can resolve to anything, so the
//! check is made on what the name resolved to, at the moment of connecting) and asks the caller
//! before following each redirect. Go's `fetchClient`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use wittyplay_cores::{Fetch, FetchError, FetchRequest, Fetched};

/// Most redirects followed; each one is first shown to the caller.
const MAX_REDIRECTS: usize = 5;

/// Fetches over the network, public addresses only.
pub struct PublicFetch {
    agent: ureq::Agent,
}

impl PublicFetch {
    /// A client that uses the proxy the host names in the environment, if there is one. With a
    /// proxy, which machines may be reached is the proxy's to say.
    pub fn new() -> Arc<PublicFetch> {
        // The ring provider, not aws-lc: it builds on every machine this runs on.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = Config::builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent("WittyPlay".to_string())
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::new(), PublicOnly(DefaultResolver::default()));
        Arc::new(PublicFetch { agent })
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

/// Keeps a name's addresses to the public ones.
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

impl Fetch for PublicFetch {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        let mut url = req.url.to_string();
        let mut sent = 0usize;
        loop {
            sent += 1;
            let mut b = self.agent.get(&url).config();
            b = b.timeout_global(req.timeout).timeout_recv_body(req.idle.map(|d: Duration| d.max(Duration::from_millis(1))));
            let res = b.build().call().map_err(|e| FetchError::Other(e.to_string()))?;
            let status = res.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let loc = res.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("");
                let next = join(&url, loc).ok_or_else(|| FetchError::Other("a redirect with nowhere to go".into()))?;
                if sent > MAX_REDIRECTS {
                    return Err(FetchError::Refused("That address sent the request round too many times.".into()));
                }
                (req.redirect)(&next, sent).map_err(FetchError::Refused)?;
                url = next;
                continue;
            }
            let content_length = res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
            return Ok(Fetched { status, final_url: url, content_length, body: Box::new(res.into_body().into_reader()) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
