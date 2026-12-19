// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The one thing that reaches the network: reading an address over HTTPS.

use std::io::Read;
use std::time::Duration;

use crate::{Fetch, MAX_FILE};

/// Reads addresses over HTTPS.
pub struct Http {
    agent: ureq::Agent,
}

impl Http {
    /// A client that gives up on a request after a minute.
    pub fn new() -> Self {
        // ring is the only TLS provider (aws-lc is left out of the build); installing it twice is harmless.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = ureq::config::Config::builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .user_agent("wittyplay-emuschema".to_string())
            .build();
        Http { agent: ureq::Agent::new_with_config(config) }
    }
}

impl Default for Http {
    fn default() -> Self {
        Http::new()
    }
}

impl Fetch for Http {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let resp = self.agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
        let status = resp.status();
        if status.as_u16() != 200 {
            return Err(format!("{url}: {} {}", status.as_u16(), status.canonical_reason().unwrap_or("")));
        }
        let mut b = Vec::new();
        resp.into_body().into_reader().take(MAX_FILE as u64 + 1).read_to_end(&mut b).map_err(|e| format!("{url}: {e}"))?;
        Ok(b)
    }
}
