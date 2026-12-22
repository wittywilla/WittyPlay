// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The settings a core starts with here when its own default doesn't suit streaming. Nestopia's
//! default filter imitates a TV signal: it triples the width, makes every frame different and
//! blurs the pixels the encoder works to keep sharp. Supafaust pins its two threads to the first
//! two CPUs, where every game on the server and everything else would then be fighting for them.

use std::collections::BTreeMap;

/// A core's starting settings, `None` when it has none.
pub fn core_options(id: &str) -> Option<BTreeMap<String, String>> {
    let pairs: &[(&str, &str)] = match id {
        "nestopia" => &[("nestopia_blargg_ntsc_filter", "disabled")],
        "mednafen_supafaust" => &[("supafaust_thread_affinity_emu", "0x0"), ("supafaust_thread_affinity_ppu", "0x0")],
        _ => return None,
    };
    Some(pairs.iter().map(|&(k, v)| (k.to_string(), v.to_string())).collect())
}
