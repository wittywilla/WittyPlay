// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What one check of one game on one core found, as one line of `results.jsonl`.

use serde::{Deserialize, Serialize};

// Outcomes, worst first. Warnings say what else was wrong with a game that ran.
pub(crate) const OUTCOME_OK: &str = "ok";
pub(crate) const OUTCOME_LOAD_FAILED: &str = "load-failed";
pub(crate) const OUTCOME_CRASH: &str = "crash";
pub(crate) const OUTCOME_HANG: &str = "hang";
pub(crate) const OUTCOME_BLANK: &str = "blank";
pub(crate) const OUTCOME_FROZEN: &str = "frozen";
pub(crate) const OUTCOME_SHUTDOWN: &str = "shut-itself-down";
pub(crate) const OUTCOME_SKIPPED: &str = "skipped";
pub(crate) const OUTCOME_TOOL_ERROR: &str = "tool-error";
/// Try again on a quieter machine.
pub(crate) const OUTCOME_TOO_SLOW: &str = "too-slow-to-judge";
/// An encrypted game, say: nothing is wrong, and nothing will try.
pub(crate) const OUTCOME_REFUSED: &str = "refused";

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// One game on one core. The field names are the report's, and the same as the Go tool wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CheckResult {
    pub console: String,
    pub core: String,
    #[serde(rename = "coreName", skip_serializing_if = "is_default")]
    pub core_name: String,
    #[serde(rename = "coreVersion", skip_serializing_if = "is_default")]
    pub core_version: String,
    #[serde(skip_serializing_if = "is_default")]
    pub file: String,
    pub index: usize,
    pub outcome: String,
    #[serde(skip_serializing_if = "is_default")]
    pub reason: String,
    #[serde(skip_serializing_if = "is_default")]
    pub warnings: Vec<String>,

    #[serde(rename = "loadMs")]
    pub load_ms: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub width: i32,
    #[serde(skip_serializing_if = "is_default")]
    pub height: i32,
    pub format: i32,
    #[serde(skip_serializing_if = "is_default")]
    pub formats: Vec<i32>,
    /// How many picture sizes the game used.
    #[serde(skip_serializing_if = "is_default")]
    pub sizes: usize,
    pub fps: f64,
    #[serde(rename = "targetFps")]
    pub target_fps: f64,
    #[serde(rename = "maxGapMs")]
    pub max_gap_ms: i64,
    pub frames: usize,
    pub dupes: usize,
    /// Frames that differed from the one before.
    pub changes: usize,
    #[serde(rename = "blankPercent")]
    pub blank_percent: f64,
    #[serde(rename = "maxColors")]
    pub max_colors: usize,
    /// On a console with two screens, the most colours seen on each.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screens: Option<[usize; 2]>,
    /// A press on the touch screen changed the picture.
    #[serde(rename = "touchReacts", skip_serializing_if = "is_default")]
    pub touch_reacts: bool,

    #[serde(rename = "sampleRate")]
    pub sample_rate: f64,
    /// Samples received against the rate promised.
    #[serde(rename = "audioRatio")]
    pub audio_ratio: f64,
    #[serde(rename = "audioPeak")]
    pub audio_peak: i32,
    #[serde(rename = "audioRms")]
    pub audio_rms: f64,

    #[serde(rename = "stateSize")]
    pub state_size: usize,
    #[serde(rename = "stateLoaded")]
    pub state_loaded: bool,
    /// Frames that matched when replayed from a state, 0 to 1.
    #[serde(rename = "stateReplay")]
    pub state_replay: f64,
    /// Which button changed the picture; empty if none did.
    #[serde(rename = "inputReacts")]
    pub input_reacts: String,
    /// `ok` or `failed`: a state restored in a new process.
    pub resume: String,
    /// As `state_replay`, in the new process.
    #[serde(rename = "resumeMatch")]
    pub resume_match: f64,
    /// Battery save size.
    #[serde(rename = "saveRam")]
    pub save_ram: usize,
    /// `ok` or `differs`; empty when the game has none.
    #[serde(rename = "saveRamRestore")]
    pub save_ram_back: String,
    #[serde(skip_serializing_if = "is_default")]
    pub discs: i32,
    /// `ok` or `failed`: the game kept running on the next disc.
    #[serde(rename = "discChange", skip_serializing_if = "is_default")]
    pub disc_change: String,

    /// Of one CPU thread.
    #[serde(rename = "cpuPercent")]
    pub cpu_percent: f64,
    #[serde(rename = "peakMb")]
    pub peak_mb: f64,
    #[serde(rename = "exitCode")]
    pub exit_code: i32,
    /// `clean`, `crash` or `timeout`.
    pub quit: String,
    #[serde(rename = "quitMs")]
    pub quit_ms: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub log: Vec<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub stderr: String,
    pub seconds: f64,
    #[serde(skip_serializing_if = "is_default")]
    pub shot: String,
}

impl CheckResult {
    /// Names a game on a core, for telling what a report already holds.
    pub(crate) fn key(&self) -> String {
        key_of(&self.core, &self.file)
    }

    pub(crate) fn warn(&mut self, w: &str) {
        self.warnings.push(w.to_string());
    }

    /// A tool failure: nothing about the game.
    pub(crate) fn tool_error(&mut self, why: impl ToString) {
        self.outcome = OUTCOME_TOOL_ERROR.into();
        self.reason = why.to_string();
    }
}

pub(crate) fn key_of(core: &str, file: &str) -> String {
    format!("{core}\0{file}")
}
