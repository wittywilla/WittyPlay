// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the test page posts back, and how a run's numbers are written down: as lines to read, and
//! as one JSON line to add to a results file.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::stats::{go_list, go_map};

/// A page leaves out what it didn't measure, or says `null`: both are nothing here.
pub fn or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// The middle and the 95th percentile of one measurement, and how many went into it.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Summary {
    /// The median.
    #[serde(deserialize_with = "or_default")]
    pub p50: f64,
    /// The 95th percentile.
    #[serde(deserialize_with = "or_default")]
    pub p95: f64,
    /// How many.
    #[serde(deserialize_with = "or_default")]
    pub n: f64,
}

/// The colours the page checked, and how far off the worst was.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Colours {
    /// The worst error, out of 255.
    #[serde(deserialize_with = "or_default")]
    pub error: f64,
    /// The colours seen.
    #[serde(deserialize_with = "or_default")]
    pub seen: Vec<Vec<f64>>,
}

/// Everything the page measured.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PageResults {
    /// Why it failed, if it did.
    #[serde(deserialize_with = "or_default")]
    pub error: String,
    /// The run's name.
    #[serde(deserialize_with = "or_default")]
    pub label: String,
    /// How it connected.
    #[serde(deserialize_with = "or_default")]
    pub kind: String,
    /// The browser.
    #[serde(deserialize_with = "or_default")]
    pub ua: String,
    /// Each stage of a frame's way.
    #[serde(deserialize_with = "or_default")]
    pub frames: BTreeMap<String, Summary>,
    /// Each stage of a press's way.
    #[serde(deserialize_with = "or_default")]
    pub presses: BTreeMap<String, Summary>,
    /// Time from a press to its effect on the glass, by pixels.
    #[serde(deserialize_with = "or_default")]
    pub glass: Summary,
    /// Time from a press to light, by pixels.
    #[serde(deserialize_with = "or_default")]
    pub photon: Summary,
    /// Time from made to handed over.
    #[serde(rename = "madeToHanded", deserialize_with = "or_default")]
    pub made: Summary,
    /// Time between frames.
    #[serde(rename = "interval", deserialize_with = "or_default")]
    pub gap: Summary,
    /// What was counted in the pixels.
    #[serde(deserialize_with = "or_default")]
    pub pixels: BTreeMap<String, f64>,
    /// Records that named the wrong frame.
    #[serde(rename = "misfiled", deserialize_with = "or_default")]
    pub mis: BTreeMap<String, f64>,
    /// What the browser's own counters said.
    #[serde(deserialize_with = "or_default")]
    pub stats: BTreeMap<String, Value>,
    /// How long the display waited, over time.
    #[serde(rename = "waitTrace", deserialize_with = "or_default")]
    pub waits: Vec<f64>,
    /// How far frames were moved.
    #[serde(deserialize_with = "or_default")]
    pub shifted: f64,
    /// How long a lost connection took to come back, each time.
    #[serde(deserialize_with = "or_default")]
    pub recoveries: Vec<f64>,
    /// Why each connection was lost.
    #[serde(rename = "dropWhy", deserialize_with = "or_default")]
    pub drop_why: BTreeMap<String, f64>,
    /// The page's memory.
    #[serde(deserialize_with = "or_default")]
    pub heap: f64,
    /// The colours.
    #[serde(deserialize_with = "or_default")]
    pub colours: Colours,
}

/// What the server says about the game, for the line above a run's numbers.
#[derive(Debug, Clone, Default)]
pub struct GameLine {
    /// The core's name.
    pub core: String,
    /// The encoder.
    pub encoder: String,
    /// The picture.
    pub width: i32,
    /// The picture.
    pub height: i32,
    /// Frames the game ran each second.
    pub game_fps: f64,
    /// Frames the encoder made each second.
    pub encoded_fps: f64,
}

/// Reads what the page posted.
pub fn read_results(b: &[u8]) -> Result<PageResults, String> {
    let r: PageResults =
        serde_json::from_slice(b).map_err(|_| format!("the page said something unreadable: {}", String::from_utf8_lossy(b)))?;
    if r.error.is_empty() { Ok(r) } else { Err(format!("the page failed: {}", r.error)) }
}

/// A browser's counters as `key=value`, sorted by key.
fn browser_line(stats: &BTreeMap<String, Value>) -> String {
    stats.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")
}

/// The lines a run prints.
pub fn report_lines(label: &str, g: &GameLine, r: &PageResults) -> Vec<String> {
    let mut out = vec![format!(
        "{label}: {}, {}, {}x{}, game {:.0} fps, encoder {:.0} fps",
        g.core, g.encoder, g.width, g.height, g.game_fps, g.encoded_fps
    )];
    let row = |out: &mut Vec<String>, name: &str, s: &Summary| {
        if s.n > 0.0 {
            out.push(format!("  {:<18} {:>7.1}  {:>7.1}   ({:.0})", name, s.p50, s.p95, s.n));
        }
    };
    out.push(format!("  {:<18} {:>7}  {:>7}", "stage, ms", "median", "95%"));
    for k in ["core", "toServer", "queue", "encode", "send", "network", "decode", "display", "total"] {
        if let Some(s) = r.frames.get(k) {
            row(&mut out, k, s);
        }
    }
    for k in ["uplink", "toRunner", "waitCore", "photon"] {
        if let Some(s) = r.presses.get(k) {
            row(&mut out, &format!("press {k}"), s);
        }
    }
    row(&mut out, "glass (pixels)", &r.glass);
    row(&mut out, "photon (pixels)", &r.photon);
    row(&mut out, "frame gap", &r.gap);
    out.push(format!("  browser: {}", browser_line(&r.stats)));
    out.push(format!("  pixels: {} records against pixels: {}", go_map(&r.pixels), go_map(&r.mis)));
    let seen: Vec<String> = r.colours.seen.iter().map(|c| go_list(c)).collect();
    out.push(format!("  colours, worst error out of 255: {} seen: [{}]", r.colours.error, seen.join(" ")));
    out.push(format!("  moved frames by {:.1} ms; waits for the display over time: {}", r.shifted, go_list(&r.waits)));
    if !r.recoveries.is_empty() {
        out.push(format!("  came back after a lost connection, ms: {} why: {}", go_list(&r.recoveries), go_map(&r.drop_why)));
    }
    out
}

/// The line to add to a results file: what the page said, and what the server says of the game.
pub fn jsonl_line(raw: &[u8], label: &str, g: &GameLine, at: &str) -> Result<String, String> {
    let mut m: serde_json::Map<String, Value> = match serde_json::from_slice(raw) {
        Ok(Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };
    m.insert("label".into(), label.into());
    m.insert("game".into(), g.core.clone().into());
    m.insert("encoder".into(), g.encoder.clone().into());
    m.insert("size".into(), format!("{}x{}", g.width, g.height).into());
    m.insert("gameFps".into(), g.game_fps.into());
    m.insert("at".into(), at.into());
    serde_json::to_string(&Value::Object(m)).map_err(|e| e.to_string())
}

/// Adds a line to the end of a file, which is made if it isn't there.
pub fn append_line(path: &str, line: &str) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    writeln!(f, "{line}").map_err(|e| format!("{path}: {e}"))
}

/// The time now, as RFC 3339.
pub fn now_rfc3339() -> String {
    jiff::Timestamp::now().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"{
        "label": "t", "kind": "webrtc", "ua": "x",
        "frames": {"core": {"p50": 2.5, "p95": 4, "n": 100}, "total": {"p50": 30, "p95": 41.5, "n": 100}, "queue": {"p50": 0, "p95": 0, "n": 0}},
        "presses": {"uplink": {"p50": 8, "p95": 12, "n": 7}},
        "glass": {"p50": 55, "p95": 70, "n": 7}, "photon": null,
        "madeToHanded": {"p50": 1, "p95": 2, "n": 3}, "interval": {"p50": 16.7, "p95": 17, "n": 99},
        "pixels": {"read": 99, "dark": 0}, "misfiled": {"0": 98},
        "stats": {"decoder": "hw", "lost": 0, "jitterBufferMs": null},
        "waitTrace": [1, 2.5], "shifted": null, "recoveries": [], "dropWhy": {},
        "heap": 1048576,
        "colours": {"error": 3, "seen": [[255, 0, 0]]},
        "unknownThing": 5
    }"#;

    #[test]
    fn a_page_that_leaves_things_out_or_says_null_still_reads() {
        let r = read_results(PAGE.as_bytes()).unwrap();
        assert_eq!(r.frames["core"], Summary { p50: 2.5, p95: 4.0, n: 100.0 });
        assert_eq!(r.photon, Summary::default());
        assert_eq!(r.shifted, 0.0);
        assert_eq!(r.heap, 1048576.0);
        assert!(r.stats["jitterBufferMs"].is_null());
        let bare = read_results(b"{}").unwrap();
        assert!(bare.frames.is_empty() && bare.colours.seen.is_empty());
    }

    #[test]
    fn a_failure_or_nonsense_is_an_error_that_says_what() {
        assert_eq!(read_results(br#"{"error":"it never came back"}"#).unwrap_err(), "the page failed: it never came back");
        assert!(read_results(b"<html>").unwrap_err().starts_with("the page said something unreadable: <html>"));
    }

    #[test]
    fn the_report_lists_only_what_was_measured_in_the_stage_order() {
        let r = read_results(PAGE.as_bytes()).unwrap();
        let g = GameLine { core: "Test".into(), encoder: "libx264".into(), width: 320, height: 240, game_fps: 60.2, encoded_fps: 59.8 };
        let lines = report_lines("run1", &g, &r);
        assert_eq!(lines[0], "run1: Test, libx264, 320x240, game 60 fps, encoder 60 fps");
        assert_eq!(lines[1], "  stage, ms           median      95%");
        assert_eq!(lines[2], "  core                   2.5      4.0   (100)");
        assert_eq!(lines[3], "  total                 30.0     41.5   (100)");
        assert!(lines.iter().all(|l| !l.contains("queue")), "a stage with nothing in it is left out");
        assert!(lines.contains(&"  press uplink           8.0     12.0   (7)".to_string()), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("  glass (pixels)")));
        assert!(lines.iter().all(|l| !l.starts_with("  photon (pixels)")));
        assert!(lines.contains(&"  browser: decoder=\"hw\" jitterBufferMs=null lost=0".to_string()));
        assert!(lines.contains(&"  pixels: map[dark:0 read:99] records against pixels: map[0:98]".to_string()));
        assert!(lines.contains(&"  colours, worst error out of 255: 3 seen: [[255 0 0]]".to_string()));
        assert!(lines.contains(&"  moved frames by 0.0 ms; waits for the display over time: [1 2.5]".to_string()));
        assert!(lines.iter().all(|l| !l.contains("came back")), "no recoveries, nothing said");
    }

    #[test]
    fn a_connection_that_came_back_is_reported() {
        let r = read_results(br#"{"recoveries":[850,1200],"dropWhy":{"ice":2}}"#).unwrap();
        let lines = report_lines("x", &GameLine::default(), &r);
        assert!(lines.contains(&"  came back after a lost connection, ms: [850 1200] why: map[ice:2]".to_string()), "{lines:?}");
    }

    #[test]
    fn the_results_line_keeps_the_pages_words_and_adds_the_servers() {
        let g = GameLine { core: "Test".into(), encoder: "libx264".into(), width: 320, height: 240, game_fps: 60.0, encoded_fps: 60.0 };
        let line = jsonl_line(PAGE.as_bytes(), "run1", &g, "2026-12-18T10:00:00Z").unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["kind"], "webrtc");
        assert_eq!(v["label"], "run1");
        assert_eq!(v["game"], "Test");
        assert_eq!(v["encoder"], "libx264");
        assert_eq!(v["size"], "320x240");
        assert_eq!(v["gameFps"], 60.0);
        assert_eq!(v["at"], "2026-12-18T10:00:00Z");
        assert_eq!(v["frames"]["core"]["p50"], 2.5);
        assert!(!line.contains('\n'));
    }

    #[test]
    fn lines_are_added_to_the_end_of_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.jsonl");
        let p = path.to_str().unwrap();
        append_line(p, "{\"a\":1}").unwrap();
        append_line(p, "{\"a\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"a\":1}\n{\"a\":2}\n");
        assert!(now_rfc3339().ends_with('Z'));
    }
}
