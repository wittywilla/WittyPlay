// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's log topics. Go's `rpc/log.go` wrote slog text lines to stderr, kept those at the level
//! `WITTYMODULE_LOG` named and those of a topic `WITTYMODULE_LOG_TOPICS` turned on, and always kept
//! audit records. Under module API 7 the SDK does all of that: it writes JSON lines to stderr from
//! `tracing` (level by `WITTY_LOG`), and the host keeps them, with the topics an administrator turned
//! on (`declares.logTopics` in witty.json) and the audit records (`HostClient::add_audit`).
//!
//! What stays here is the topic ids: a record says which it is for with a `topic` field
//! (`tracing::debug!(topic = log::CORE, ...)`), and the games' records say `cat = "games"` (libretro
//! games) or `cat = "emulators"` (standalone emulators).

/// What each game's core says as it runs.
pub const CORE: &str = "core";
/// How each game runner ended, when it ended normally.
pub const RUNNER: &str = "runner";
/// Frame rate and encoding time while a game is watched.
pub const CAPTURE: &str = "capture";
/// Firmware and BIOS files found or missing.
pub const FIRMWARE: &str = "firmware";
/// Emulator settings saved, by name.
pub const SETTINGS: &str = "settings";

/// Every topic, in the order witty.json lists them.
pub const TOPICS: [&str; 5] = [CORE, RUNNER, CAPTURE, FIRMWARE, SETTINGS];

#[cfg(test)]
mod tests {
    use super::TOPICS;

    /// The topics a record may name are the ones the manifest offers an administrator.
    #[test]
    fn topics_are_the_manifests() {
        let m: serde_json::Value = serde_json::from_str(include_str!("../../../witty.json")).expect("witty.json");
        let ids: Vec<&str> = m["declares"]["logTopics"].as_array().expect("logTopics").iter().filter_map(|t| t["id"].as_str()).collect();
        assert_eq!(ids, TOPICS);
    }
}
