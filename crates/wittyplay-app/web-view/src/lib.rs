// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyMediaSDK's `witty-webview-gtk` as the library that goes beside the app.

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub use web_view::*;
