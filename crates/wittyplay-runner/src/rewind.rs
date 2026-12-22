// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Keeps recent save states in a fixed amount of memory. Only the newest state is whole. Each older
//! one is the difference from the one after it, stored as runs of unchanged bytes and XORed bytes.
//! A game changes little in a frame, so these are small, and the oldest can be dropped at any time
//! without touching the rest.

use std::collections::VecDeque;

/// The rewind buffer.
#[derive(Debug, Default)]
pub struct RewindBuffer {
    /// The most memory it may hold, the whole state included.
    max: i64,
    /// The most steps back it keeps.
    max_step: usize,
    cur: Vec<u8>,
    /// Oldest first.
    deltas: VecDeque<Vec<u8>>,
    /// What it holds, in bytes.
    pub(crate) held: i64,
    scratch: Vec<u8>,
}

impl RewindBuffer {
    /// A buffer of this many bytes that goes back this many steps.
    pub fn new(max_bytes: i64, max_steps: usize) -> RewindBuffer {
        RewindBuffer { max: max_bytes, max_step: max_steps, ..RewindBuffer::default() }
    }

    /// Adds the state from this moment. It reports false when a single state is too big to keep,
    /// and the buffer is empty then.
    pub fn push(&mut self, state: &[u8]) -> bool {
        if state.len() as i64 > self.max / 2 {
            self.reset();
            return false;
        }
        if self.cur.len() != state.len() {
            // Some cores' states change size. There's no difference to take across that.
            self.reset();
            self.cur = state.to_vec();
            self.held = state.len() as i64;
            return true;
        }
        self.scratch.clear();
        encode_delta(&mut self.scratch, &self.cur, state);
        self.cur.copy_from_slice(state);
        let d = self.scratch.clone();
        self.held += d.len() as i64;
        self.deltas.push_back(d);
        while !self.deltas.is_empty() && (self.held > self.max || self.deltas.len() > self.max_step) {
            if let Some(old) = self.deltas.pop_front() {
                self.held -= old.len() as i64;
            }
        }
        true
    }

    /// Steps back one state. The slice stays valid until the next call.
    pub fn pop(&mut self) -> Option<&[u8]> {
        let d = self.deltas.pop_back()?;
        if !apply_delta(&mut self.cur, &d) {
            self.reset();
            return None;
        }
        self.held -= d.len() as i64;
        Some(&self.cur)
    }

    /// How many steps back it holds.
    pub fn len(&self) -> usize {
        self.deltas.len()
    }

    /// Whether it holds no step back.
    pub fn is_empty(&self) -> bool {
        self.deltas.is_empty()
    }

    /// How many bytes it holds.
    pub fn held(&self) -> i64 {
        self.held
    }

    fn reset(&mut self) {
        self.cur = Vec::new();
        self.deltas.clear();
        self.held = 0;
    }

    /// Whether it holds a state at all.
    #[cfg(test)]
    pub(crate) fn has_state(&self) -> bool {
        !self.cur.is_empty()
    }
}

fn put_uvarint(dst: &mut Vec<u8>, mut x: u64) {
    while x >= 0x80 {
        dst.push(x as u8 | 0x80);
        x >>= 7;
    }
    dst.push(x as u8);
}

/// Reads a varint: the value and how many bytes it took, or `None` for too short or too long.
fn uvarint(b: &[u8]) -> Option<(u64, usize)> {
    let mut x: u64 = 0;
    let mut s = 0;
    for (i, &c) in b.iter().enumerate() {
        if i == 10 {
            return None;
        }
        if c < 0x80 {
            if i == 9 && c > 1 {
                return None;
            }
            return Some((x | (c as u64) << s, i + 1));
        }
        x |= ((c & 0x7f) as u64) << s;
        s += 7;
    }
    None
}

/// Appends the difference between two states of one size: pairs of "this many unchanged bytes, then
/// this many XORed ones".
fn encode_delta(dst: &mut Vec<u8>, a: &[u8], b: &[u8]) {
    let n = a.len();
    let mut i = 0;
    while i < n {
        let mut same = i;
        while same + 8 <= n && a[same..same + 8] == b[same..same + 8] {
            same += 8;
        }
        while same < n && a[same] == b[same] {
            same += 1;
        }
        let mut end = same;
        while end < n && a[end] != b[end] {
            end += 1;
        }
        put_uvarint(dst, (same - i) as u64);
        put_uvarint(dst, (end - same) as u64);
        dst.extend(a[same..end].iter().zip(&b[same..end]).map(|(x, y)| x ^ y));
        i = end;
    }
}

/// Undoes [`encode_delta`] in place. XOR works in both directions.
fn apply_delta(cur: &mut [u8], mut d: &[u8]) -> bool {
    let mut i: usize = 0;
    while !d.is_empty() {
        let Some((same, n)) = uvarint(d) else { return false };
        d = &d[n..];
        let Some((run, n)) = uvarint(d) else { return false };
        d = &d[n..];
        let left = (cur.len() - i) as u64;
        if same > left || run > left - same || run > d.len() as u64 {
            return false;
        }
        i += same as usize;
        for k in 0..run as usize {
            cur[i + k] ^= d[k];
        }
        i += run as usize;
        d = &d[run as usize..];
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small generator, so a test is the same every time without an engine.
    pub(crate) struct Rng(u64);
    impl Rng {
        pub(crate) fn new(seed: u64) -> Rng {
            Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }
        pub(crate) fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        pub(crate) fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        pub(crate) fn byte(&mut self) -> u8 {
            (self.next() >> 24) as u8
        }
    }

    /// A run of save states that change a little each time, as a game's do.
    fn states(n: usize, size: usize, seed: u64) -> Vec<Vec<u8>> {
        let mut r = Rng::new(seed);
        let mut cur: Vec<u8> = (0..size).map(|_| r.byte()).collect();
        (0..n)
            .map(|_| {
                for _ in 0..1 + r.below(40) {
                    let at = r.below(size);
                    cur[at] = r.byte();
                }
                cur.clone()
            })
            .collect()
    }

    #[test]
    fn rewind_restores_every_state_exactly() {
        let all = states(200, 4096, 1);
        let mut b = RewindBuffer::new(16 << 20, 1000);
        for s in &all {
            assert!(b.push(s), "refused a state it has room for");
        }
        for i in (0..all.len() - 1).rev() {
            let got = b.pop().unwrap_or_else(|| panic!("ran out at {i}"));
            assert_eq!(got, &all[i][..], "state {i} came back different");
        }
        assert!(b.pop().is_none(), "went further back than there was");
    }

    /// Whatever a game does, rewind stays inside its memory, however long it runs.
    #[test]
    fn rewind_stays_inside_its_memory() {
        const LIMIT: i64 = 256 << 10;
        let mut r = Rng::new(2);
        let mut b = RewindBuffer::new(LIMIT, 1 << 30);
        let mut state = vec![0u8; 32 << 10];
        for i in 0..20000 {
            // Busy frames change a lot of the state, which is the hard case.
            for _ in 0..2000 {
                let at = r.below(state.len());
                state[at] = r.byte();
            }
            assert!(b.push(&state), "refused a state that fits");
            assert!(b.held <= LIMIT, "frame {i}: holding {} bytes, over {LIMIT}", b.held);
            assert!(!(i > 0 && i % 500 == 0 && b.is_empty()), "kept nothing");
        }
        // What's left is still a sound chain, back to the oldest kept.
        while b.pop().is_some() {}
        assert!(b.has_state(), "the chain broke before its end");
    }

    #[test]
    fn rewind_keeps_no_more_than_its_steps() {
        let mut b = RewindBuffer::new(16 << 20, 10);
        for s in states(100, 256, 3) {
            b.push(&s);
        }
        assert_eq!(b.len(), 10, "kept {} steps, want 10", b.len());
    }

    #[test]
    fn rewind_refuses_a_state_that_wont_fit() {
        let mut b = RewindBuffer::new(1024, 100);
        assert!(!b.push(&[0u8; 4096]), "kept a state bigger than its memory");
        assert_eq!(b.held, 0, "holds {} after refusing", b.held);
    }

    /// Some cores' states change size. That's a fresh start, not a corrupted chain.
    #[test]
    fn rewind_survives_a_state_changing_size() {
        let mut b = RewindBuffer::new(1 << 20, 100);
        for s in states(5, 100, 4) {
            b.push(&s);
        }
        let other = states(3, 200, 5);
        for s in &other {
            b.push(s);
        }
        assert_eq!(b.pop().map(<[u8]>::to_vec), Some(other[1].clone()), "the states after the change came back wrong");
        assert!(b.pop().is_some(), "lost the first state after the change");
        assert!(b.pop().is_none(), "went back across the change");
    }

    /// The delta decoder never sees untrusted data in normal use, but it must not be able to run off
    /// the end of the state whatever it's given.
    #[test]
    fn apply_delta_refuses_nonsense() {
        let mut cur = vec![0u8; 64];
        let mut r = Rng::new(6);
        for _ in 0..5000 {
            let d: Vec<u8> = (0..r.below(64)).map(|_| r.byte()).collect();
            apply_delta(&mut cur, &d); // must not panic
        }
        let big = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01, 0x01, 0x00];
        assert!(!apply_delta(&mut cur, &big), "accepted a run past the end");
    }

    #[test]
    fn varints_round_trip_as_go_writes_them() {
        for x in [0u64, 1, 127, 128, 300, 1 << 32, u64::MAX] {
            let mut b = Vec::new();
            put_uvarint(&mut b, x);
            assert_eq!(uvarint(&b), Some((x, b.len())), "{x}");
        }
        assert_eq!(uvarint(&[0x80]), None, "too short");
        assert_eq!(uvarint(&[0xff; 11]), None, "too long");
    }
}
