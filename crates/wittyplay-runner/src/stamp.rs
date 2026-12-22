// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Numbers drawn into the picture, so that what arrives at the far end can be matched to what left
//! without believing anything else on the way. A strip along the top holds the frame's number and
//! the newest input it saw, each 16 bits, most significant first, as white or black cells that
//! survive any encoder. `web/latency.ts` reads them back.
//!
//! Only `wittyplay-probe` asks for this. It never runs in a normal game.

use wittyplay_engine as engine;
use wittyplay_ipc::FrameTiming;

/// How many cells the strip has.
pub const STAMP_BITS: usize = 32;

/// The size of a cell for a picture of this size. Two pixels of chroma resolution and a little
/// ringing fit well inside it on the smallest picture a console draws.
pub fn stamp_cell(w: usize, h: usize) -> (usize, usize) {
    ((w / 40).max(4), (h / 28).max(4))
}

/// The colours drawn under the numbers: red, green and blue and the rest. `web/latency.ts` has them
/// too.
pub const STAMP_COLOURS: [[u8; 3]; 9] =
    [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255], [255, 0, 255], [128, 128, 128], [64, 128, 192], [192, 96, 48]];

/// Draws the numbers into a packed frame of this size and format. A picture too small for the strip
/// is left alone.
pub fn stamp_frame(frame: &mut [u8], w: usize, h: usize, format: i32, t: &FrameTiming) {
    let bpp = engine::bytes_per_pixel(format);
    let (cw, ch) = stamp_cell(w, h);
    if bpp == 0 || cw * STAMP_BITS > w || ch > h || frame.len() < w * h * bpp {
        return;
    }
    let bits = ((t.seq as u16 as u32) << 16) | t.input_seq as u16 as u32;
    for i in 0..STAMP_BITS {
        let v = if bits & (1 << (STAMP_BITS - 1 - i)) != 0 { 0xff } else { 0 };
        for y in 0..ch {
            let start = y * w * bpp + i * cw * bpp;
            frame[start..start + cw * bpp].fill(v);
        }
    }
    // Known colours under the numbers, each two cells wide, for seeing what the path has done to
    // them.
    if ch * 2 > h {
        return;
    }
    for (i, c) in STAMP_COLOURS.iter().enumerate() {
        let px = pixel_bytes(*c, format);
        for y in ch..ch * 2 {
            let start = y * w * bpp + i * 2 * cw * bpp;
            let Some(row) = frame.get_mut(start..start + 2 * cw * bpp) else { return };
            for chunk in row.chunks_exact_mut(bpp) {
                chunk.copy_from_slice(&px[..bpp]);
            }
        }
    }
}

fn pixel_bytes(c: [u8; 3], format: i32) -> Vec<u8> {
    let (r, g, b) = (c[0] as u16, c[1] as u16, c[2] as u16);
    match format {
        engine::FORMAT_XRGB8888 => vec![c[2], c[1], c[0], 0xff],
        engine::FORMAT_RGB565 => {
            let v = (r >> 3 << 11) | (g >> 2 << 5) | (b >> 3);
            v.to_le_bytes().to_vec()
        }
        _ => {
            let v = (r >> 3 << 10) | (g >> 3 << 5) | (b >> 3);
            v.to_le_bytes().to_vec()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Does what `web/latency.ts` does: it looks at the middle of each cell.
    fn read_stamp(frame: &[u8], w: usize, h: usize, bpp: usize) -> (u16, u16) {
        let (cw, ch) = stamp_cell(w, h);
        let mut bits: u32 = 0;
        for i in 0..STAMP_BITS {
            let p = &frame[(ch / 2) * w * bpp + (i * cw + cw / 2) * bpp..];
            bits <<= 1;
            if p[0] > 128 {
                bits |= 1;
            }
        }
        ((bits >> 16) as u16, bits as u16)
    }

    #[test]
    fn the_numbers_in_a_picture_read_back() {
        for (w, h, format) in [
            (256, 224, engine::FORMAT_XRGB8888),
            (320, 240, engine::FORMAT_RGB565),
            (1280, 896, engine::FORMAT_XRGB8888),
            (256, 384, engine::FORMAT_0RGB1555),
        ] {
            let bpp = engine::bytes_per_pixel(format);
            let mut frame = vec![0x55u8; w * h * bpp];
            stamp_frame(&mut frame, w, h, format, &FrameTiming { seq: 0x1234ABCD, input_seq: 0xF00F, ..FrameTiming::default() });
            let (seq, input) = read_stamp(&frame, w, h, bpp);
            assert!(seq == 0xABCD && input == 0xF00F, "{w}x{h} {format}: read {seq:x} and {input:x}");
            // The rest of the picture is left alone.
            assert_eq!(frame[frame.len() - 1], 0x55, "{w}x{h}: the stamp reached the bottom");
        }
    }

    #[test]
    fn a_picture_too_small_for_the_strip_is_left_alone() {
        let mut frame = vec![0u8; 16 * 16 * 4];
        stamp_frame(
            &mut frame,
            16,
            16,
            engine::FORMAT_XRGB8888,
            &FrameTiming { seq: 0xFFFF_FFFF, input_seq: 0xFFFF, ..FrameTiming::default() },
        );
        assert!(frame.iter().all(|b| *b == 0), "it drew anyway");
    }

    #[test]
    fn the_known_colours_are_drawn_under_the_numbers() {
        let (w, h) = (320, 240);
        let mut frame = vec![0u8; w * h * 4];
        stamp_frame(&mut frame, w, h, engine::FORMAT_XRGB8888, &FrameTiming::default());
        let (cw, ch) = stamp_cell(w, h);
        for (i, c) in STAMP_COLOURS.iter().enumerate() {
            let at = (ch * w + i * 2 * cw) * 4;
            assert_eq!(&frame[at..at + 4], &[c[2], c[1], c[0], 0xff], "colour {i}");
        }
    }
}
