// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How long each stage of the path takes, measured on real frames. Every frame carries a record of
//! when it passed each stage on the server. A client that asks for them gets them over an unreliable
//! channel, adds what it saw, and can then say where the time went on this game, on this machine,
//! right now.
//!
//! A viewer that doesn't ask pays nothing but a few time readings.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use wittyplay_ipc as ipc;

/// Client: an f64 of its own clock.
pub const TIMING_PING: u8 = 0xF1;
/// Server: that f64, then an i64 of Unix nanoseconds.
pub const TIMING_PONG: u8 = 0xF2;
/// Client: one byte, 1 to have frame records sent.
pub const TIMING_SUBSCRIBE: u8 = 0xF3;
/// Server: one frame's record.
pub const TIMING_RECORD: u8 = 0xF4;
/// Client: one byte, a [`LatencyMode`].
pub const TIMING_LATENCY: u8 = 0xF5;
/// Client: an i16 of tenths of a millisecond to move the frames by.
pub const TIMING_SHIFT: u8 = 0xF6;
/// Client: it needs a keyframe.
pub const TIMING_KEYFRAME: u8 = 0xF7;
/// Client: it decodes frames itself, so its browser's requests mean nothing.
pub const TIMING_DIRECT: u8 = 0xF8;

/// The choice a person makes between speed and steadiness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatencyMode {
    /// No extra wait.
    Fastest = 0,
    /// May ride out a bad moment.
    Balanced = 1,
    /// The browser's own judgement.
    Steady = 2,
}

impl LatencyMode {
    /// A mode by the number a client sends.
    pub fn from_byte(b: u8) -> Option<LatencyMode> {
        match b {
            0 => Some(LatencyMode::Fastest),
            1 => Some(LatencyMode::Balanced),
            2 => Some(LatencyMode::Steady),
            _ => None,
        }
    }

    /// A mode by the name a hello gives it.
    pub fn named(name: &str) -> LatencyMode {
        match name {
            "balanced" => LatencyMode::Balanced,
            "steady" => LatencyMode::Steady,
            _ => LatencyMode::Fastest,
        }
    }

    /// How long the browser may hold frames, in the playout delay extension's units of 10 ms:
    /// `(min, max)`, or `None` to say nothing.
    pub fn playout_limits(self) -> Option<(u16, u16)> {
        match self {
            LatencyMode::Steady => None,
            LatencyMode::Balanced => Some((0, 8)),
            LatencyMode::Fastest => Some((0, 0)),
        }
    }
}

/// One frame's journey, in Unix nanoseconds.
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameTrace {
    /// What the runner says about the picture.
    pub timing: ipc::FrameTiming,
    /// When the input it saw reached the server.
    pub input_server: i64,
    /// When the whole picture had arrived from the runner.
    pub server_in: i64,
    /// When it went to the encoder.
    pub enc_in: i64,
    /// When the encoded frame came back.
    pub enc_out: i64,
    /// When the last packet had gone to the network.
    pub sent: i64,
    /// The RTP timestamp.
    pub rtp: u32,
    /// Encoded bytes.
    pub size: i32,
    /// A keyframe.
    pub key: bool,
}

/// The size of one record.
pub const TRACE_RECORD_SIZE: usize = 1 + 1 + 4 * 4 + 8 * 8;

impl FrameTrace {
    /// Writes the record a client reads (`parseRecord` in the web player's latency code).
    pub fn append_record(&self, mut b: Vec<u8>) -> Vec<u8> {
        b.push(TIMING_RECORD);
        b.push(u8::from(self.key));
        for v in [self.timing.seq, self.timing.input_seq, self.rtp, self.size as u32] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in [
            self.input_server,
            self.timing.input_at,
            self.timing.run_start,
            self.timing.run_end,
            self.server_in,
            self.enc_in,
            self.enc_out,
            self.sent,
        ] {
            b.extend_from_slice(&(v as u64).to_le_bytes());
        }
        b
    }
}

/// Holds the frames inside an encoder, in order. What comes out says which frame it is by its
/// timestamp, because counting would be wrong after any frame an encoder drops.
#[derive(Debug)]
pub struct TraceRing {
    st: Mutex<RingState>,
}

#[derive(Debug)]
struct RingState {
    at: Box<[FrameTrace; 128]>,
    head: usize,
    tail: usize,
}

impl Default for TraceRing {
    fn default() -> Self {
        TraceRing { st: Mutex::new(RingState { at: Box::new([FrameTrace::default(); 128]), head: 0, tail: 0 }) }
    }
}

impl TraceRing {
    /// Puts a frame in.
    pub fn push(&self, t: FrameTrace) {
        let mut r = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let i = r.head % 128;
        r.at[i] = t;
        r.head += 1;
        if r.head - r.tail > 128 {
            r.tail = r.head - 128;
        }
    }

    /// Finds the frame that was nth to go in, and forgets it and everything before it.
    pub fn take(&self, n: i64) -> Option<FrameTrace> {
        let mut r = self.st.lock().unwrap_or_else(|e| e.into_inner());
        if n < r.tail as i64 || n >= r.head as i64 || n < 0 {
            return None;
        }
        let n = n as usize;
        r.tail = n + 1;
        Some(r.at[n % 128])
    }

    /// How many are inside.
    pub fn len(&self) -> usize {
        let r = self.st.lock().unwrap_or_else(|e| e.into_inner());
        r.head - r.tail
    }

    /// Whether none are.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Turns a timestamp from the encoder into which frame that was, counting from the first one given
/// to it at this frame rate.
pub fn frame_index(ts: Duration, fps: f64) -> i64 {
    (ts.as_secs_f64() * fps).round() as i64
}

/// Remembers when numbered inputs reached the server. Input numbers come from a client, so this only
/// ever holds a few times, whatever it's sent.
#[derive(Debug)]
pub struct InputClock {
    at: [AtomicI64; 64],
}

impl Default for InputClock {
    fn default() -> Self {
        InputClock { at: std::array::from_fn(|_| AtomicI64::new(0)) }
    }
}

impl InputClock {
    /// Notes that input `seq` has just arrived.
    pub fn note(&self, seq: u32) {
        if seq != 0 {
            self.at[(seq % 64) as usize].store(crate::unix_nanos(), Ordering::Relaxed);
        }
    }

    /// When input `seq` arrived, or 0.
    pub fn when(&self, seq: u32) -> i64 {
        if seq == 0 { 0 } else { self.at[(seq % 64) as usize].load(Ordering::Relaxed) }
    }
}

/// How long the core took over each frame, and how long the picture took to reach the server, for
/// the newest 512 frames. It's for measuring, and costs two numbers a frame.
#[derive(Debug, Default)]
pub struct FrameTimesRing {
    st: Mutex<FtState>,
}

#[derive(Debug)]
struct FtState {
    core: Vec<f64>,
    transit: Vec<f64>,
    gap: Vec<f64>,
    n: usize,
    last_end: i64,
}

impl Default for FtState {
    fn default() -> Self {
        FtState { core: vec![0.0; 512], transit: vec![0.0; 512], gap: vec![0.0; 512], n: 0, last_end: 0 }
    }
}

/// The median and the 95th percentile, in milliseconds, of the core's time on a frame and of the
/// picture's way to the server, over the newest frames (up to 512).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameTimes {
    /// The core's median time.
    pub core_p50: f64,
    /// The core's 95th percentile.
    pub core_p95: f64,
    /// The way to the server, median.
    pub transit_p50: f64,
    /// The way to the server, 95th percentile.
    pub transit_p95: f64,
    /// The gaps between pictures: the 99th percentile.
    pub gap_p99: f64,
    /// The longest gap, where a stutter shows that a median hides.
    pub gap_max: f64,
    /// The gaps longer than twice the median one: frames a player sees stutter.
    pub hitches: i32,
    /// How many frames.
    pub frames: usize,
}

impl FrameTimesRing {
    /// Takes one picture: the core's time on it, its way to the server, and when it was ready.
    pub fn add(&self, core_ms: f64, transit_ms: f64, end: i64) {
        let mut f = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let i = f.n % 512;
        f.core[i] = core_ms;
        f.transit[i] = transit_ms;
        f.gap[i] = 0.0;
        if f.last_end > 0 && end > f.last_end {
            f.gap[i] = (end - f.last_end) as f64 / 1e6;
        }
        f.last_end = end;
        f.n += 1;
    }

    /// Reads the numbers and starts counting again.
    pub fn take(&self) -> FrameTimes {
        let mut f = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let n = f.n.min(512);
        let mut core = f.core[..n].to_vec();
        let mut transit = f.transit[..n].to_vec();
        let mut gap: Vec<f64> = f.gap[..n].iter().copied().filter(|v| *v != 0.0).collect();
        f.n = 0;
        drop(f);
        if n == 0 {
            return FrameTimes::default();
        }
        for v in [&mut core, &mut transit, &mut gap] {
            v.sort_by(|a, b| a.total_cmp(b));
        }
        let at = |v: &[f64], q: f64| -> f64 {
            if v.is_empty() {
                return 0.0;
            }
            v[(v.len() - 1).min((v.len() as f64 * q) as usize)]
        };
        let mut out = FrameTimes {
            core_p50: at(&core, 0.5),
            core_p95: at(&core, 0.95),
            transit_p50: at(&transit, 0.5),
            transit_p95: at(&transit, 0.95),
            gap_p99: at(&gap, 0.99),
            frames: n,
            ..FrameTimes::default()
        };
        if let Some(last) = gap.last() {
            out.gap_max = *last;
            let limit = 2.0 * at(&gap, 0.5);
            out.hitches = gap.iter().filter(|g| **g > limit).count() as i32;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(seq: u32) -> FrameTrace {
        FrameTrace { timing: ipc::FrameTiming { seq, ..Default::default() }, ..Default::default() }
    }

    #[test]
    fn frames_are_found_by_number_not_by_counting() {
        let r = TraceRing::default();
        for i in 0..5 {
            r.push(trace(i + 100));
        }
        // The encoder dropped the first frame: frame 1 is what came out first.
        let got = r.take(1).expect("frame 1");
        assert_eq!(got.timing.seq, 101);
        assert!(r.take(0).is_none(), "a frame already gone came back");
        let got = r.take(3).expect("frame 3");
        assert!(got.timing.seq == 103 && r.len() == 1, "took {}, left {}", got.timing.seq, r.len());
        assert!(r.take(9).is_none(), "a frame that never went in came out");
    }

    #[test]
    fn frame_index_survives_millisecond_rounding() {
        for fps in [59.94, 60.0, 60.0988, 50.0, 29.97] {
            let mut n = 0i64;
            while n < 100000 {
                let ms = (n as f64 * 1000.0 / fps).round();
                assert_eq!(frame_index(Duration::from_millis(ms as u64), fps), n, "at {fps} fps, frame {n}");
                n += 777;
            }
        }
    }

    #[test]
    fn a_record_is_the_size_a_client_expects() {
        let tr = FrameTrace {
            timing: ipc::FrameTiming { seq: 7, input_seq: 9, input_at: 1, run_start: 2, run_end: 3 },
            input_server: 4,
            server_in: 5,
            enc_in: 6,
            enc_out: 8,
            sent: 10,
            rtp: 11,
            size: 12,
            key: true,
        };
        let b = tr.append_record(Vec::new());
        assert!(b.len() == TRACE_RECORD_SIZE && b[0] == TIMING_RECORD && b[1] == 1, "got {} bytes", b.len());
        let u32at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert!(u32at(2) == 7 && u32at(6) == 9 && u32at(10) == 11, "the numbers are out of place");
        for (i, want) in [4i64, 1, 2, 3, 5, 6, 8, 10].iter().enumerate() {
            let got = i64::from_le_bytes(b[18 + i * 8..26 + i * 8].try_into().unwrap());
            assert_eq!(got, *want, "time {i}");
        }
    }

    #[test]
    fn an_input_clock_holds_little_whatever_its_sent() {
        let c = InputClock::default();
        let mut i = 1u32;
        while i < 100000 {
            c.note(i);
            i += 13;
        }
        assert_eq!(c.when(0), 0, "0 means no number");
        c.note(0);
        assert_ne!(c.when(99999 - (99999 % 13) + 1), 0);
        assert_eq!(c.when(0), 0);
    }

    #[test]
    fn frame_times() {
        let f = FrameTimesRing::default();
        assert_eq!(f.take().frames, 0, "empty");
        for i in 1..=100i64 {
            f.add(i as f64, 1.0, i * 16_000_000 + (i / 50) * 84_000_000);
        }
        let got = f.take();
        assert!(
            got.frames == 100
                && got.core_p50 == 51.0
                && got.core_p95 == 96.0
                && got.transit_p50 == 1.0
                && got.gap_max == 100.0
                && got.gap_p99 == 100.0,
            "got {got:?}"
        );
        assert_eq!(f.take().frames, 0, "taking starts again");
    }
}
