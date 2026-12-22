// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The report: `results.jsonl` as games finish, `summary.txt` at the end, and contact sheets of
//! each core's pictures for eyes to go over.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use crate::config::Config;
use crate::proc::first_line;
use crate::result::*;

/// Opens `results.jsonl`: one line per check, written as it finishes, so a run that is stopped
/// keeps what it found. With `-continue` it reads what is there.
pub(crate) fn open_report(c: &Config) -> io::Result<(File, Vec<CheckResult>)> {
    let path = c.out.join("results.jsonl");
    if !c.keep_going {
        return Ok((File::create(path)?, Vec::new()));
    }
    let mut done = Vec::new();
    if let Ok(f) = File::open(&path) {
        for line in BufReader::new(f).lines().map_while(Result::ok) {
            if let Ok(r) = serde_json::from_str::<CheckResult>(&line) {
                done.push(r);
            }
        }
    }
    let f = OpenOptions::new().create(true).append(true).open(path)?;
    Ok((f, done))
}

#[derive(Default)]
struct Tally {
    games: usize,
    outcomes: BTreeMap<String, usize>,
    warnings: BTreeMap<String, usize>,
    fps_ratio: Vec<f64>,
    cpu: Vec<f64>,
    peak: f64,
    failed: Vec<usize>,
    reasons: BTreeMap<String, usize>,
}

fn counts(m: &BTreeMap<String, usize>) -> String {
    let mut keys: Vec<(&String, &usize)> = m.iter().collect();
    keys.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    keys.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ")
}

/// Writes `summary.txt` and prints it. It names no games: those are in `results.jsonl`, and a
/// failed game is given by its number there.
pub(crate) fn write_summary(c: &Config, all: &[CheckResult]) -> io::Result<()> {
    let mut by: BTreeMap<String, (String, Tally)> = BTreeMap::new();
    for r in all {
        let (_, t) = by.entry(format!("{}/{}", r.console, r.core)).or_insert_with(|| (r.core.clone(), Tally::default()));
        t.games += 1;
        *t.outcomes.entry(r.outcome.clone()).or_default() += 1;
        for w in &r.warnings {
            *t.warnings.entry(w.clone()).or_default() += 1;
        }
        if r.target_fps > 0.0 && r.fps > 0.0 {
            t.fps_ratio.push(r.fps / r.target_fps);
        }
        if r.cpu_percent > 0.0 {
            t.cpu.push(r.cpu_percent);
        }
        t.peak = t.peak.max(r.peak_mb);
        if r.outcome != OUTCOME_OK && r.outcome != OUTCOME_REFUSED {
            t.failed.push(r.index);
            let reason = if r.outcome == OUTCOME_TOO_SLOW {
                r.outcome.clone() // each gives its own frame count, which only makes the list long
            } else {
                format!("{}: {}", r.outcome, first_line(&r.reason))
            };
            *t.reasons.entry(reason).or_default() += 1;
        }
    }
    let mut b = String::new();
    let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M").to_string();
    let _ = writeln!(b, "wittyplay-check, {now}, {:.0} seconds a game, memory limit {} MB\n", c.seconds, c.memory_mb);
    for (k, (core, t)) in &mut by {
        let ok = t.outcomes.get(OUTCOME_OK).copied().unwrap_or(0);
        let _ = writeln!(b, "{k}: {} games, {ok} ok", t.games);
        if t.outcomes.len() > 1 || ok == 0 {
            let _ = writeln!(b, "  outcomes: {}", counts(&t.outcomes));
        }
        if !t.warnings.is_empty() {
            let _ = writeln!(b, "  warnings: {}", counts(&t.warnings));
        }
        if !t.fps_ratio.is_empty() {
            t.fps_ratio.sort_by(f64::total_cmp);
            t.cpu.sort_by(f64::total_cmp);
            let _ = write!(
                b,
                "  speed: median {:.0}% of target, worst {:.0}%",
                100.0 * t.fps_ratio[t.fps_ratio.len() / 2],
                100.0 * t.fps_ratio[0]
            );
            if !t.cpu.is_empty() {
                let _ = write!(b, "; CPU median {:.0}% of a thread, worst {:.0}%", t.cpu[t.cpu.len() / 2], t.cpu[t.cpu.len() - 1]);
            }
            if t.peak > 0.0 {
                let _ = write!(b, "; peak memory {:.0} MB", t.peak);
            }
            b.push('\n');
        }
        let mut reasons: Vec<(&String, &usize)> = t.reasons.iter().collect();
        reasons.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        for (reason, n) in reasons {
            let _ = writeln!(b, "  {n} x {reason}");
        }
        if !t.failed.is_empty() {
            t.failed.sort_unstable();
            let nums: Vec<String> = t.failed.iter().map(|n| n.to_string()).collect();
            let _ = writeln!(b, "  not ok, by number: {}", nums.join(" "));
        }
        if c.shots {
            make_sheets(c, core, all);
        }
    }
    print!("\n{b}");
    fs::write(c.out.join("summary.txt"), b)
}

// -------------------------------------------------------------------------- the contact sheets

const COLS: usize = 14;
const ROWS: usize = 10;
const TW: usize = 128;
const TH: usize = 112;

/// A picture as RGBA bytes.
struct Image {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

/// Joins each core's pictures into pages a person can look over: wrong colours and garbled
/// pictures are things only eyes catch.
fn make_sheets(c: &Config, core: &str, all: &[CheckResult]) {
    let mut list: Vec<&CheckResult> = all.iter().filter(|r| r.core == core && !r.shot.is_empty()).collect();
    list.sort_by_key(|r| r.index);
    let dir = c.out.join("sheets");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    for (page, chunk) in list.chunks(COLS * ROWS).enumerate() {
        let mut sheet = Image { w: COLS * TW, h: ROWS * TH, rgba: vec![0; COLS * TW * ROWS * TH * 4] };
        let mut key = String::new();
        for (i, r) in chunk.iter().enumerate() {
            let Some(img) = read_png(&r.shot) else { continue };
            let (x, y) = ((i % COLS) * TW, (i / COLS) * TH);
            fit(&mut sheet, x, y, TW - 1, TH - 1, &img);
            let _ = writeln!(key, "row {} col {}: #{} {}", i / COLS + 1, i % COLS + 1, r.index, r.outcome);
        }
        let name = format!("{core}-{:02}", page + 1);
        let _ = write_png(&dir.join(format!("{name}.png")), &sheet);
        let _ = fs::write(dir.join(format!("{name}.txt")), key);
    }
}

fn write_png(path: &Path, img: &Image) -> io::Result<()> {
    let f = io::BufWriter::new(File::create(path)?);
    let mut enc = png::Encoder::new(f, img.w as u32, img.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(io::Error::other)?;
    w.write_image_data(&img.rgba).map_err(io::Error::other)?;
    w.finish().map_err(io::Error::other)
}

fn read_png(path: &str) -> Option<Image> {
    let bytes = fs::read(path).ok()?;
    let mut reader = png::Decoder::new(io::Cursor::new(bytes)).read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let step = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        _ => return None,
    };
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &buf[y * info.line_size..];
        for x in 0..w {
            rgba.extend_from_slice(&row[x * step..x * step + 3]);
            rgba.push(if step == 4 { row[x * 4 + 3] } else { 255 });
        }
    }
    Some(Image { w, h, rgba })
}

/// Draws `img` scaled into a rectangle of `dst`, with nearest-neighbour.
fn fit(dst: &mut Image, x0: usize, y0: usize, dw: usize, dh: usize, img: &Image) {
    for y in 0..dh {
        for x in 0..dw {
            let from = ((y * img.h / dh) * img.w + x * img.w / dw) * 4;
            let to = ((y0 + y) * dst.w + x0 + x) * 4;
            dst.rgba[to..to + 4].copy_from_slice(&img.rgba[from..from + 4]);
        }
    }
}
