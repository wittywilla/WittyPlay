// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

#![allow(dead_code, missing_docs)]

use wittyplay_gameid::{Finding, sniff_bytes};

pub fn sniff(b: &[u8]) -> Finding {
    sniff_bytes(b)
}

/// A small fixed-seed generator, so the mutation tests are the same on every run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn step(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// A number below `n` (0 when `n` is 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.step() % n as u64) as usize }
    }
    pub fn byte(&mut self) -> u8 {
        (self.step() >> 24) as u8
    }
}
