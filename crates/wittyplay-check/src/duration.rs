// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Durations as Go wrote and read them (`90s`, `1m30s`, `250ms`), so a command line from before
//! the port still works and the report's words are the same.

use std::time::Duration;

/// Reads `2m`, `90s`, `1h30m`, `1.5s`, `250ms`. A bare `0` is zero.
pub(crate) fn parse(s: &str) -> Result<Duration, String> {
    let bad = || format!("invalid duration {s:?}");
    let t = s.strip_prefix('+').unwrap_or(s);
    if t == "0" {
        return Ok(Duration::ZERO);
    }
    if t.is_empty() {
        return Err(bad());
    }
    let mut total = 0.0f64;
    let mut rest = t;
    while !rest.is_empty() {
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
        let num: f64 = rest[..end].parse().map_err(|_| bad())?;
        rest = &rest[end..];
        let unit_end = rest.find(|c: char| c.is_ascii_digit() || c == '.').unwrap_or(rest.len());
        let scale = match &rest[..unit_end] {
            "ns" => 1e-9,
            "us" | "\u{b5}s" | "\u{3bc}s" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return Err(bad()),
        };
        total += num * scale;
        rest = &rest[unit_end..];
    }
    if !total.is_finite() || total > 1e9 {
        return Err(bad());
    }
    Ok(Duration::from_secs_f64(total))
}

fn trim(v: f64) -> String {
    let s = format!("{v:.9}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Writes a duration as Go does: `2m0s`, `1m30s`, `500ms`.
pub(crate) fn show(d: Duration) -> String {
    let secs = d.as_secs();
    let frac = d.subsec_nanos();
    if secs == 0 {
        return match frac {
            0 => "0s".to_string(),
            1..=999 => format!("{frac}ns"),
            1_000..=999_999 => format!("{}\u{b5}s", trim(f64::from(frac) / 1e3)),
            _ => format!("{}ms", trim(f64::from(frac) / 1e6)),
        };
    }
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    let seconds = if frac == 0 { s.to_string() } else { trim(s as f64 + f64::from(frac) / 1e9) };
    if h > 0 {
        format!("{h}h{m}m{seconds}s")
    } else if m > 0 {
        format!("{m}m{seconds}s")
    } else {
        format!("{seconds}s")
    }
}

/// Rounds to a whole number of `unit`, as Go's `Round` does (halves go up).
pub(crate) fn round(d: Duration, unit: Duration) -> Duration {
    let u = unit.as_nanos().max(1);
    let n = d.as_nanos();
    let rounded = (n + u / 2) / u * u;
    Duration::from_nanos(u64::try_from(rounded).unwrap_or(u64::MAX))
}
