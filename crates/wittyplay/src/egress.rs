// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The one way out to the network: [`Egress`] answers the metadata crate's [`Http`] over the host's
//! egress proxy. The host sets `HTTPS_PROXY`/`HTTP_PROXY` and only lets the manifest's `network`
//! hosts through it, so nothing here decides who may be reached; this only refuses what isn't a web
//! address, caps what is read, and honours a call's cancel and deadline.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;
use wittyplay_meta::{Ctx, Http, Request, Response};

/// How long one request may take when its call has no deadline of its own.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);

/// Most redirects followed; each one is checked to be a web address.
const MAX_REDIRECTS: u32 = 5;

/// An [`Http`] that goes out through the host's proxy.
pub struct Egress {
    agent: ureq::Agent,
}

impl Egress {
    /// A client that uses the proxy named by the environment, if there is one.
    pub fn new() -> Arc<Egress> {
        // ring is the only TLS provider (aws-lc is left out of the build); installing it twice is harmless.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(MAX_REDIRECTS)
            .timeout_global(Some(DEFAULT_TIMEOUT))
            .user_agent(wittyplay_meta::client::USER_AGENT.to_string())
            .build();
        Arc::new(Egress { agent: ureq::Agent::new_with_config(config) })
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

impl Http for Egress {
    fn send(&self, ctx: &Ctx, req: &Request, max_body: usize) -> Result<Response, String> {
        if let Some(e) = ctx.err() {
            return Err(e.to_string());
        }
        if !is_web_address(&req.url) {
            return Err("not a web address".into());
        }
        let timeout = ctx.remaining().map(|d| d.max(Duration::from_millis(1)));
        let method = if req.method.eq_ignore_ascii_case("POST") { "POST" } else { "GET" };
        let sent = {
            let mut b = ureq::http::Request::builder().method(method).uri(&req.url);
            for (n, v) in &req.headers {
                b = b.header(n, v);
            }
            let r = b.body(req.body.clone()).map_err(|_| "the request can't be made".to_string())?;
            match timeout {
                Some(t) => {
                    let r = self.agent.configure_request(r).timeout_global(Some(t)).build();
                    self.agent.run(r)
                }
                None => self.agent.run(r),
            }
        };
        let res = sent.map_err(|e| strip_address(&e.to_string()))?;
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

/// An error from the transport may name the address, which can hold a login: only its kind stays.
fn strip_address(e: &str) -> String {
    match e.find("://") {
        Some(_) => "the site did not answer".to_string(),
        None => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::is_web_address;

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
}
