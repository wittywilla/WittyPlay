// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Core fixes are the runner's corrections to what a core gets, made on this machine as the core
//! runs: nothing in a core's file is changed, and no core is built here. A core looks up every
//! graphics function it uses through the runner, so the runner can hand it a stand-in that fixes
//! what goes wrong. They're on unless an administrator turns them off (Settings, Games, Advanced,
//! `gamingCoreFixes`); with them off, a core gets what it would from any frontend, and whatever
//! needed a fix goes back to how it was.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

/// One fix: what it's called, which cores it's for, and what it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreFix {
    /// Its id.
    pub id: String,
    /// Its title.
    pub title: String,
    /// What it does.
    pub about: String,
    /// The cores it is for.
    pub cores: Vec<String>,
}

/// Every fix the runner makes.
pub static CORE_FIXES: LazyLock<Vec<CoreFix>> = LazyLock::new(|| {
    vec![CoreFix {
        id: "vulkan-surface-size".into(),
        title: "Dolphin draws with Vulkan".into(),
        about: "Dolphin builds its pictures at the size of the surface it's given. The runner's is a hidden window, whose size Windows makes 120 by 0 pixels, so on Vulkan every frame was black. The runner says the surface takes any size, as a server's headless one does, and Dolphin draws at its real size.".into(),
        cores: vec!["dolphin".into()],
    }]
});

/// The fixes made for a core.
pub fn fixes_for(core_id: &str) -> Vec<CoreFix> {
    CORE_FIXES.iter().filter(|f| f.cores.iter().any(|c| c == core_id)).cloned().collect()
}
