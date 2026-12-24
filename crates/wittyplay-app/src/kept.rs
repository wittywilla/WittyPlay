// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the window itself remembers. The library, the settings and the saves are the module's.

use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "window.json";

/// Where the window was.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// How big it was.
    pub size: (f32, f32),
    /// Where, when the system says.
    pub position: Option<(i32, i32)>,
    /// It filled the screen.
    pub fullscreen: bool,
}

/// What is kept.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The window's place.
    pub window: Option<Place>,
    /// Games may be looked up online. Nobody is asked until the person turns it on.
    pub lookups: bool,
}

impl Kept {
    /// Reads it. A file that can't be read is as none.
    pub fn load(data: &Path) -> Self {
        std::fs::read(data.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Writes it.
    pub fn save(&self, data: &Path) {
        let bytes = serde_json::to_vec_pretty(self).unwrap_or_default();
        if let Err(e) = witty_app::paths::write(&data.join(FILE), &bytes) {
            log::warn!("The window's place can't be kept: {e}");
        }
    }
}
