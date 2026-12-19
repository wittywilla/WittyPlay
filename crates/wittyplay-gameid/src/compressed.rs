// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! CSO and ZSO are disc images compressed block by block, so a block can be read without the ones before it.
//! PlayStation 2 and PSP games both use them, so what's inside is the only way to tell them apart. The
//! sector-by-sector code is here so that the disc checks can read one exactly as they read an ordinary image.

use std::cell::RefCell;
use std::io::{self, Read};

use flate2::read::DeflateDecoder;

use crate::{Finding, ReadAt, at, disc, le32, le64};

pub(crate) const MAX_COMPRESSED_BLOCK: i64 = 1 << 20;

/// The disc inside a `.cso` or `.zso`.
pub(crate) struct CompressedIso<'a> {
    r: &'a dyn ReadAt,
    zso: bool,
    pub(crate) size: i64,
    block_size: i64,
    align: u32,
    index: Vec<u32>,
    /// The last block read: discs are read in small steps.
    cache: RefCell<Option<(i64, Vec<u8>)>>,
}

/// Why a block couldn't be read.
enum BlockError {
    Eof,
    Damaged,
}

impl<'a> CompressedIso<'a> {
    pub(crate) fn open(r: &'a dyn ReadAt, file_size: i64) -> Result<CompressedIso<'a>, &'static str> {
        let h = at(r, 0, 0x18).ok_or("too short")?;
        let (size, block_size, align) = (le64(&h[8..]) as i64, i64::from(le32(&h[16..])), u32::from(h[21]));
        if block_size <= 0 || block_size > MAX_COMPRESSED_BLOCK || align > 16 || size <= 0 || size > 1 << 40 {
            return Err("impossible header");
        }
        let blocks = (size + block_size - 1) / block_size;
        // Only the start of a disc is ever wanted, and a file can claim any number of blocks.
        let want = (blocks + 1).min(1 << 16);
        if 0x18 + want * 4 > file_size {
            return Err("cut short");
        }
        let raw = at(r, 0x18, (want * 4) as usize).ok_or("cut short")?;
        let index = raw.as_chunks::<4>().0.iter().map(|w| le32(w)).collect();
        Ok(CompressedIso { r, zso: &h[..4] == b"ZISO", size, block_size, align, index, cache: RefCell::new(None) })
    }

    /// Makes block `n` the one in the cache.
    fn load(&self, n: i64) -> Result<(), BlockError> {
        if matches!(&*self.cache.borrow(), Some((c, _)) if *c == n) {
            return Ok(());
        }
        if n < 0 || n + 1 >= self.index.len() as i64 {
            return Err(BlockError::Eof);
        }
        let n_us = n as usize;
        let plain = self.index[n_us] & 0x8000_0000 != 0;
        let start = i64::from(self.index[n_us] & 0x7fff_ffff) << self.align;
        let end = i64::from(self.index[n_us + 1] & 0x7fff_ffff) << self.align;
        if end <= start || end - start > 2 * MAX_COMPRESSED_BLOCK {
            return Err(BlockError::Damaged);
        }
        let raw = at(self.r, start, (end - start) as usize).ok_or(BlockError::Eof)?;
        let out = if plain {
            raw
        } else if self.zso {
            lz4_block(&raw, self.block_size as usize).ok_or(BlockError::Damaged)?
        } else {
            let mut out = Vec::new();
            DeflateDecoder::new(&raw[..]).take(self.block_size as u64 + 1).read_to_end(&mut out).map_err(|_| BlockError::Damaged)?;
            out
        };
        *self.cache.borrow_mut() = Some((n, out));
        Ok(())
    }
}

impl ReadAt for CompressedIso<'_> {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        let off = off as i64;
        let mut done = 0;
        while done < buf.len() {
            let pos = off + done as i64;
            if self.load(pos / self.block_size).is_err() {
                return Ok(done);
            }
            let cache = self.cache.borrow();
            let Some((_, blk)) = &*cache else { return Ok(done) };
            let inside = (pos % self.block_size) as usize;
            if inside >= blk.len() {
                return Ok(done);
            }
            let n = (buf.len() - done).min(blk.len() - inside);
            buf[done..done + n].copy_from_slice(&blk[inside..inside + n]);
            done += n;
        }
        Ok(done)
    }
}

/// Decodes one LZ4 block into at most `limit` bytes.
fn lz4_block(src: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(limit);
    let mut i = 0;
    while i < src.len() {
        let token = src[i];
        i += 1;
        let mut n = usize::from(token >> 4);
        if n == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                n += usize::from(b);
                if b != 255 {
                    break;
                }
            }
        }
        if i + n > src.len() || out.len() + n > limit {
            return None;
        }
        out.extend_from_slice(&src[i..i + n]);
        i += n;
        if i >= src.len() {
            break; // the last sequence has no match
        }
        if i + 2 > src.len() {
            return None;
        }
        let back = usize::from(src[i]) | usize::from(src[i + 1]) << 8;
        i += 2;
        let mut m = usize::from(token & 15);
        if m == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                m += usize::from(b);
                if b != 255 {
                    break;
                }
            }
        }
        m += 4;
        if back == 0 || back > out.len() || out.len() + m > limit {
            return None;
        }
        for _ in 0..m {
            // overlaps are allowed, so one at a time
            let c = out[out.len() - back];
            out.push(c);
        }
    }
    Some(out)
}

/// Looks at the disc inside a `.cso` or `.zso`.
pub(crate) fn sniff_compressed_iso(r: &dyn ReadAt, size: i64) -> Finding {
    let Ok(c) = CompressedIso::open(r, size) else {
        return Finding::proof_only("It starts like a compressed disc image, but its header makes no sense.");
    };
    if let Some(mut f) = disc::sniff_disc(&c, c.size) {
        if !f.proof.is_empty() && !f.console.is_empty() {
            f.proof.push_str(" (Read from inside the compressed image.)");
        }
        return f;
    }
    Finding::proof_only("It's a compressed disc image, with nothing on it that says which console it's for.")
}

#[cfg(test)]
mod tests {
    use super::lz4_block;

    #[test]
    fn lz4_decodes_literals_and_overlapping_matches() {
        // token: 1 literal, match length 4+2; offset 1 repeats the literal.
        let out = lz4_block(&[0x12, b'a', 1, 0, 0x00], 100).unwrap();
        assert_eq!(out, b"aaaaaaa");
        assert!(lz4_block(&[0x12, b'a', 0, 0], 100).is_none(), "a zero offset is damage");
        assert!(lz4_block(&[0x12, b'a', 1, 0], 3).is_none(), "output past the limit is damage");
    }
}
