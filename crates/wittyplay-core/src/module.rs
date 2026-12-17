// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's manifest, as the bits this port needs. The manifest plumbing for API 6 (what the
//! server reads to find and run a module) is not ported: `module.json` is replaced by `witty.json`
//! later. What stays is the embedded text and a small reader of the fields tests and callers use.

use serde::Deserialize;

/// The manifest text.
pub const MANIFEST_JSON: &str = include_str!("../module.json");

/// What a module offers over the wire.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Capabilities {
    /// The versions of the runner protocol the module speaks.
    #[serde(default)]
    pub ipc: Vec<String>,
}

/// The parsed manifest, only what is used here.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Manifest {
    /// Its id.
    #[serde(default)]
    pub id: String,
    /// Its version.
    #[serde(default)]
    pub version: String,
    /// What it offers.
    #[serde(default)]
    pub capabilities: Capabilities,
}

/// Reads the embedded manifest.
pub fn manifest() -> Result<Manifest, serde_json::Error> {
    serde_json::from_str(MANIFEST_JSON)
}
