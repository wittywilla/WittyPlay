// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay as a standalone desktop app: a local WittyHost with the WittyPlay module inside it, and
//! the module's own web pages in a window, so a person can play their games without a
//! WittyMediaServer. It is an interim, thin main (docs/port/wittyplay-app.md); it folds into `witty app`.

pub mod browse;
pub mod config;
pub mod core;
pub mod library;
pub mod lock;
pub mod paths;
pub mod server;
#[cfg(feature = "window")]
pub mod window;
