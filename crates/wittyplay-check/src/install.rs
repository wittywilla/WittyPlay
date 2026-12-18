// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `-install`: the console's offered cores, put in the cores folder with the module's own
//! installer. The server hands a download to its host to check and place; this program has no
//! host, so the one place that counts is the cores folder, and the build the release pinned is
//! still checked before anything is put there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ureq::config::Config;
use wittyplay_core::Console;
use wittyplay_cores::{Fetch, FetchError, FetchRequest, Fetched, Manager, NativeVerify};

use crate::duration;

/// Most redirects followed; the installer is asked about each.
const MAX_REDIRECTS: usize = 5;

/// Puts a downloaded core in the cores folder.
pub(crate) struct PlaceInto(pub PathBuf);

impl NativeVerify for PlaceInto {
    fn verify(&self, file: &Path) -> Result<PathBuf, String> {
        let name = file.file_name().ok_or("that file has no name")?;
        let to = self.0.join(name);
        let _ = std::fs::remove_file(&to);
        std::fs::rename(file, &to).map_err(|e| e.to_string())?;
        Ok(to)
    }
}

/// The HTTP client for a core's download.
pub(crate) struct Net {
    agent: ureq::Agent,
}

impl Net {
    pub(crate) fn new() -> Net {
        // ring is the only TLS provider (aws-lc is left out of the build); installing it twice is harmless.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = Config::builder().http_status_as_error(false).max_redirects(0).max_redirects_will_error(false).build();
        Net { agent: ureq::Agent::new_with_config(config) }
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

impl Fetch for Net {
    fn get(&self, req: &FetchRequest<'_>) -> Result<Fetched, FetchError> {
        let deadline = req.timeout.map(|t| Instant::now() + t);
        let mut url = req.url.to_string();
        let mut sent = 0usize;
        loop {
            sent += 1;
            let request = ureq::http::Request::builder()
                .method("GET")
                .uri(&url)
                .body(Vec::<u8>::new())
                .map_err(|_| FetchError::Other("the request can't be made".into()))?;
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
            let idle = req.idle.map(|d| d.max(Duration::from_millis(1)));
            let request = self.agent.configure_request(request).timeout_global(left).timeout_recv_body(idle).build();
            let res = self.agent.run(request).map_err(|e| FetchError::Other(e.to_string()))?;
            let status = res.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let loc = res.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                let next = join(&url, &loc).ok_or_else(|| FetchError::Other("a redirect with nowhere to go".into()))?;
                drop(res);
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

/// Installs every core offered for these consoles, with the same code an administrator's click
/// runs.
pub(crate) fn install_all(mgr: &Manager, consoles: &[Console]) {
    let mut seen = HashSet::new();
    let cancel = AtomicBool::new(false);
    for cn in consoles {
        for core in &cn.cores {
            if !seen.insert(core.id.clone()) {
                continue;
            }
            if mgr.find(&core.id).is_some() {
                println!("install {}: already here", core.id);
                continue;
            }
            let began = Instant::now();
            match mgr.install(&core.id, &cancel) {
                Err(e) => println!("install {}: FAILED: {e}", core.id),
                Ok(got) => {
                    let size = got.and_then(|g| std::fs::metadata(g.path).ok()).map_or(0, |m| m.len());
                    let took = duration::round(began.elapsed(), Duration::from_millis(100));
                    println!("install {}: ok, {:.1} MB in {}", core.id, size as f64 / (1u64 << 20) as f64, duration::show(took));
                }
            }
        }
    }
}
