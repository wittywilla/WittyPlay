// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `soak`: plays one game for a long time and writes down everything that would give away a leak or
//! a slow decline: frame rates, each stage's delay, memory and handles of everything involved, and
//! how much sound has been stretched to keep it in time. At the end it says whether the second half
//! looks any worse than the first.

use std::io::Write;
use std::time::{Duration, Instant};

use crate::flags::{Spec, parse};
use crate::game::GAME_FLAGS;
use crate::procs::{proc_info, threads};
use crate::results::PageResults;
use crate::rig::{RIG_FLAGS, Rig, RigFlags};
use crate::stats::{go_map, mean};

const SOAK_FLAGS: &[Spec] =
    &[Spec::float("minutes", "65", "how long to run"), Spec::text("out", "soak.csv", "the file to write a line a minute to")];

/// The columns of the file. The server's memory is this program's own, and its threads stand where
/// a garbage-collected program had its goroutines.
pub const HEAD: [&str; 31] = [
    "minute",
    "gameFps",
    "encodedFps",
    "glassP50",
    "glassP95",
    "photonP50",
    "photonP95",
    "framesRead",
    "skipped",
    "dropped",
    "lost",
    "audioBufferMs",
    "audioConcealed",
    "audioFaster",
    "audioSlower",
    "serverMB",
    "threads",
    "runnerMB",
    "runnerHandles",
    "encoderMB",
    "encoderHandles",
    "browserHeapMB",
    "kbps",
    "encoderRestarts",
    "drops",
    "pageBlack",
    "pageBlackRuns",
    "screenFrames",
    "screenBlack",
    "screenFlashes",
    "dropWhy",
];

/// One minute of the run.
#[derive(Debug, Clone, Default)]
pub struct SoakLine {
    /// What goes in the file.
    pub cells: Vec<String>,
    /// Frames the game ran a second.
    pub game_fps: f64,
    /// The glass delay's median.
    pub glass: f64,
    /// The runner's memory.
    pub runner_mb: f64,
    /// This program's memory.
    pub server_mb: f64,
    /// The encoder's memory.
    pub encoder_mb: f64,
    /// The page's memory.
    pub browser_mb: f64,
    /// This program's threads.
    pub threads: usize,
    /// The runner's open handles.
    pub handles: usize,
}

/// A line of a CSV file: a field is quoted when it has a comma, a quote, a line break, or starts
/// with a space.
pub fn csv_line(cells: &[String]) -> String {
    cells
        .iter()
        .map(|c| {
            if c.contains([',', '"', '\n', '\r']) || c.starts_with([' ', '\t']) {
                format!("\"{}\"", c.replace('"', "\"\""))
            } else {
                c.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn f2(v: f64) -> String {
    format!("{v:.2}")
}

/// What the page counted in its pixels, as a whole number.
fn pixel(p: &PageResults, k: &str) -> i64 {
    p.pixels.get(k).copied().unwrap_or(0.0) as i64
}

/// A browser counter, or 0.
fn stat(p: &PageResults, k: &str) -> f64 {
    p.stats.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0)
}

/// Takes one minute's numbers, from the page, the game and every process involved.
fn sample(rig: &Rig, minute: usize, p: &PageResults, prev_bytes: &mut f64) -> SoakLine {
    let sess = rig.session();
    let st = sess.stats();
    let pids = sess.processes();
    let me = std::process::id();
    let (server_mb, _) = proc_info(me);
    let n_threads = threads(me);
    let (runner_mb, runner_h) = proc_info(pids.runner);
    let (encoder_mb, encoder_h) = proc_info(pids.video);
    let bytes = stat(p, "kbps");
    let kbps = (bytes - *prev_bytes) * 8.0 / 1000.0 / 60.0;
    *prev_bytes = bytes;
    let browser_mb = p.heap / (1 << 20) as f64;
    let cells = vec![
        minute.to_string(),
        f2(st.game_fps),
        f2(st.encoded_fps),
        f2(p.glass.p50),
        f2(p.glass.p95),
        f2(p.photon.p50),
        f2(p.photon.p95),
        pixel(p, "read").to_string(),
        pixel(p, "skipped").to_string(),
        f2(stat(p, "dropped")),
        f2(stat(p, "lost")),
        f2(stat(p, "audioBufferMs")),
        f2(stat(p, "audioConcealed")),
        f2(stat(p, "audioFaster")),
        f2(stat(p, "audioSlower")),
        f2(server_mb),
        n_threads.to_string(),
        f2(runner_mb),
        runner_h.to_string(),
        f2(encoder_mb),
        encoder_h.to_string(),
        f2(browser_mb),
        f2(kbps),
        pids.video_starts.to_string(),
        p.recoveries.len().to_string(),
        pixel(p, "dark").to_string(),
        pixel(p, "darkRuns").to_string(),
        rig.screen.frames.load(std::sync::atomic::Ordering::Relaxed).to_string(),
        rig.screen.black.load(std::sync::atomic::Ordering::Relaxed).to_string(),
        rig.screen.runs.load(std::sync::atomic::Ordering::Relaxed).to_string(),
        go_map(&p.drop_why),
    ];
    debug_assert_eq!(cells.len(), HEAD.len(), "a cell for every column");
    SoakLine {
        cells,
        game_fps: st.game_fps,
        glass: p.glass.p50,
        runner_mb,
        server_mb,
        encoder_mb,
        browser_mb,
        threads: n_threads,
        handles: runner_h,
    }
}

/// Compares the first ten minutes with the last: each line of the table, and whether anything grew
/// by more than it is allowed to.
pub fn judge(first: &[SoakLine], last: &[SoakLine], minutes: usize) -> (Vec<String>, bool) {
    type Get = fn(&SoakLine) -> f64;
    let rows: [(&str, Get, f64); 7] = [
        ("glass ms", |x| x.glass, 3.0),
        ("runner MB", |x| x.runner_mb, 32.0),
        ("server MB", |x| x.server_mb, 16.0),
        ("encoder MB", |x| x.encoder_mb, 32.0),
        ("page MB", |x| x.browser_mb, 32.0),
        ("threads", |x| x.threads as f64, 8.0),
        ("runner handles", |x| x.handles as f64, 16.0),
    ];
    let mut lines = vec![format!("after {minutes} minutes, first ten against last ten:")];
    let mut worse = false;
    for (name, get, slack) in rows {
        let a = mean(&first.iter().map(get).collect::<Vec<_>>());
        let b = mean(&last.iter().map(get).collect::<Vec<_>>());
        let verdict = if b > a + slack {
            worse = true;
            "WORSE"
        } else {
            "ok"
        };
        lines.push(format!("  {name:<16} {a:>9.1} {b:>9.1}  {verdict}"));
    }
    (lines, worse)
}

/// Plays one game for a long time and writes down how it goes.
pub fn soak(args: &[String]) -> Result<(), String> {
    let p = parse("soak", &[GAME_FLAGS, RIG_FLAGS, SOAK_FLAGS], args)?;
    let flags = RigFlags::from_parsed(&p)?;
    let (minutes, out) = (p.float("minutes"), p.text("out"));
    crate::runtime()?.block_on(async move {
        let rig = Rig::start(flags, &[("every", "60")]).await?;
        let r = watch(&rig, minutes, &out).await;
        rig.close().await;
        r
    })
}

async fn watch(rig: &Rig, minutes: f64, out: &str) -> Result<(), String> {
    let mut file = std::fs::File::create(out).map_err(|e| format!("{out}: {e}"))?;
    let head: Vec<String> = HEAD.iter().map(|s| s.to_string()).collect();
    writeln!(file, "{}", csv_line(&head)).map_err(|e| e.to_string())?;
    let sess = rig.session();
    let began = Instant::now();
    let length = Duration::try_from_secs_f64(minutes * 60.0).map_err(|_| "-minutes must be a length of time".to_string())?;
    let deadline = tokio::time::sleep(length);
    tokio::pin!(deadline);
    let mut results = rig.results.lock().await;
    let mut partial = rig.partial.lock().await;
    let (mut minute, mut prev_bytes) = (0usize, 0.0f64);
    let (mut first, mut last): (Vec<SoakLine>, Vec<SoakLine>) = (Vec::new(), Vec::new());
    loop {
        tokio::select! {
            () = &mut deadline => {
                if first.is_empty() || last.is_empty() {
                    return Err("nothing was measured".into());
                }
                let (lines, worse) = judge(&first, &last, minute);
                for l in lines {
                    println!("{l}");
                }
                return if worse { Err("something grew".into()) } else { Ok(()) };
            }
            () = sess.done() => return Err(format!("the game ended {}s in", began.elapsed().as_secs())),
            b = results.recv() => return Err(format!("the page stopped: {}", String::from_utf8_lossy(&b.unwrap_or_default()))),
            b = partial.recv() => {
                let Some(b) = b else { continue };
                let Ok(p) = serde_json::from_slice::<PageResults>(&b) else { continue };
                minute += 1;
                let line = sample(rig, minute, &p, &mut prev_bytes);
                let _ = writeln!(file, "{}", csv_line(&line.cells));
                let _ = file.flush();
                println!(
                    "{minute:3} min: game {:.0} fps, glass {:.1}/{:.1} ms, press {:.1}/{:.1} ms, runner {:.0} MB, server {:.0} MB, encoder {:.0} MB, page {:.0} MB, {} threads",
                    line.game_fps, line.glass, p.glass.p95, p.photon.p50, p.photon.p95, line.runner_mb, line.server_mb, line.encoder_mb, line.browser_mb, line.threads
                );
                println!(
                    "         drops {} {}, encoder starts {}, black decoded {} in {} runs, screen {}",
                    p.recoveries.len(),
                    go_map(&p.drop_why),
                    sess.processes().video_starts,
                    pixel(&p, "dark"),
                    pixel(&p, "darkRuns"),
                    rig.screen.summary()
                );
                if first.len() < 10 {
                    first.push(line.clone());
                }
                last.push(line);
                if last.len() > 10 {
                    last.remove(0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(glass: f64, runner_mb: f64, threads: usize) -> SoakLine {
        SoakLine { glass, runner_mb, threads, ..SoakLine::default() }
    }

    #[test]
    fn the_file_has_a_column_for_every_cell_a_minute_makes() {
        assert_eq!(HEAD.len(), 31);
        assert_eq!(HEAD[0], "minute");
        assert_eq!(HEAD[30], "dropWhy");
        assert_eq!(HEAD.iter().collect::<std::collections::HashSet<_>>().len(), HEAD.len(), "no column twice");
    }

    #[test]
    fn a_csv_line_quotes_what_needs_it() {
        let cells: Vec<String> = ["1", "a,b", "say \"hi\"", " lead", "map[ice:2 x:1]", ""].iter().map(|s| s.to_string()).collect();
        assert_eq!(csv_line(&cells), "1,\"a,b\",\"say \"\"hi\"\"\",\" lead\",map[ice:2 x:1],");
    }

    #[test]
    fn a_run_that_holds_steady_is_ok_and_one_that_grows_is_worse() {
        let first: Vec<SoakLine> = (0..10).map(|_| line(20.0, 200.0, 30)).collect();
        let steady: Vec<SoakLine> = (0..10).map(|_| line(21.0, 210.0, 31)).collect();
        let (lines, worse) = judge(&first, &steady, 65);
        assert!(!worse);
        assert_eq!(lines[0], "after 65 minutes, first ten against last ten:");
        assert_eq!(lines.len(), 8);
        assert!(lines.iter().skip(1).all(|l| l.ends_with("ok")));

        let leaking: Vec<SoakLine> = (0..10).map(|_| line(20.0, 400.0, 30)).collect();
        let (lines, worse) = judge(&first, &leaking, 65);
        assert!(worse);
        let runner = lines.iter().find(|l| l.contains("runner MB")).unwrap();
        assert!(runner.ends_with("WORSE"), "{runner}");
        assert!(lines.iter().find(|l| l.contains("glass ms")).unwrap().ends_with("ok"));
    }

    #[test]
    fn the_margin_is_what_may_grow_before_it_counts() {
        let first = vec![line(10.0, 100.0, 10)];
        let (_, worse) = judge(&first, &[line(13.0, 100.0, 10)], 1);
        assert!(!worse, "3 ms more is inside the margin");
        let (_, worse) = judge(&first, &[line(13.5, 100.0, 10)], 1);
        assert!(worse);
        let (_, worse) = judge(&first, &[line(10.0, 100.0, 18)], 1);
        assert!(!worse, "8 more threads is inside the margin");
    }

    #[test]
    fn what_the_page_counts_is_read_as_whole_numbers_and_missing_is_zero() {
        let p: PageResults = serde_json::from_str(r#"{"pixels":{"read":12,"dark":2},"stats":{"kbps":1000,"decoder":"hw"}}"#).unwrap();
        assert_eq!(pixel(&p, "read"), 12);
        assert_eq!(pixel(&p, "skipped"), 0);
        assert_eq!(stat(&p, "kbps"), 1000.0);
        assert_eq!(stat(&p, "decoder"), 0.0);
    }
}
