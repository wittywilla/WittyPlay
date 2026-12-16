//! Reads a picture's type and size from its header alone, as Go's `image.DecodeConfig` does for
//! JPEG, PNG and WebP, without decoding any pixels.

/// What a header says.
pub(crate) struct Config {
    /// "jpeg", "png" or "webp".
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn decode_config(b: &[u8]) -> Option<Config> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(b)
    } else if b.starts_with(b"\xff\xd8") {
        jpeg(b)
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        webp(b)
    } else {
        None
    }
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn png(b: &[u8]) -> Option<Config> {
    let mut i = 8;
    let (mut w, mut h) = (0, 0);
    let mut seen_ihdr = false;
    loop {
        let head = b.get(i..i + 8)?;
        let len = be32(head) as usize;
        let kind = &head[4..8];
        let data = b.get(i + 8..i + 8 + len)?;
        let crc = b.get(i + 8 + len..i + 12 + len)?;
        let mut h32 = crc32fast::Hasher::new();
        h32.update(kind);
        h32.update(data);
        if h32.finalize() != be32(crc) {
            return None;
        }
        i += 12 + len;
        if !seen_ihdr {
            if kind != b"IHDR" || len != 13 {
                return None;
            }
            w = be32(data);
            h = be32(&data[4..]);
            let (depth, color) = (data[8], data[9]);
            let ok = match color {
                0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                2 | 4 | 6 => matches!(depth, 8 | 16),
                3 => matches!(depth, 1 | 2 | 4 | 8),
                _ => false,
            };
            if !ok || data[10] != 0 || data[11] != 0 || data[12] > 1 || w == 0 || h == 0 || w > i32::MAX as u32 || h > i32::MAX as u32 {
                return None;
            }
            seen_ihdr = true;
            if color != 3 {
                return Some(Config { format: "png", width: w, height: h });
            }
        } else if kind == b"PLTE" {
            if len == 0 || !len.is_multiple_of(3) || len > 768 {
                return None;
            }
            return Some(Config { format: "png", width: w, height: h });
        } else if kind == b"IDAT" {
            return None;
        }
    }
}

fn jpeg(b: &[u8]) -> Option<Config> {
    let mut i = 2;
    loop {
        // find the next marker
        while *b.get(i)? != 0xff {
            i += 1;
        }
        while *b.get(i)? == 0xff {
            i += 1;
        }
        let m = *b.get(i)?;
        i += 1;
        if m == 0 || m == 0x01 || (0xd0..=0xd8).contains(&m) {
            continue; // stuffed byte, TEM, RSTn, SOI: no length
        }
        if m == 0xd9 || m == 0xda {
            return None; // end of image or start of scan before any frame header
        }
        let len = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        if len < 2 {
            return None;
        }
        let seg = b.get(i + 2..i + len)?;
        match m {
            0xc0..=0xc2 => {
                if seg.len() < 6 || seg[0] != 8 {
                    return None;
                }
                let h = u16::from_be_bytes([seg[1], seg[2]]) as u32;
                let w = u16::from_be_bytes([seg[3], seg[4]]) as u32;
                let n = seg[5] as usize;
                if w == 0 || h == 0 || !matches!(n, 1 | 3 | 4) || seg.len() != 6 + 3 * n {
                    return None;
                }
                return Some(Config { format: "jpeg", width: w, height: h });
            }
            0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => return None, // frame types Go can't read
            _ => {}
        }
        i += len;
    }
}

fn webp(b: &[u8]) -> Option<Config> {
    let riff = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
    let end = (riff + 8).min(b.len());
    let mut i = 12;
    let mut canvas: Option<(u32, u32)> = None;
    while i + 8 <= end {
        let kind = &b[i..i + 4];
        let len = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        let data = b.get(i + 8..(i + 8 + len).min(end))?;
        let (w, h) = match kind {
            b"VP8X" => {
                if data.len() < 10 {
                    return None;
                }
                let w = 1 + (data[4] as u32 | (data[5] as u32) << 8 | (data[6] as u32) << 16);
                let h = 1 + (data[7] as u32 | (data[8] as u32) << 8 | (data[9] as u32) << 16);
                canvas = Some((w, h));
                (0, 0)
            }
            b"VP8 " => {
                if data.len() < 10 || data[3..6] != [0x9d, 0x01, 0x2a] || data[0] & 1 != 0 {
                    return None;
                }
                let w = (u16::from_le_bytes([data[6], data[7]]) & 0x3fff) as u32;
                let h = (u16::from_le_bytes([data[8], data[9]]) & 0x3fff) as u32;
                (w, h)
            }
            b"VP8L" => {
                if data.len() < 5 || data[0] != 0x2f {
                    return None;
                }
                let v = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
                (1 + (v & 0x3fff), 1 + ((v >> 14) & 0x3fff))
            }
            _ => (0, 0),
        };
        if w != 0 {
            if w == 0 || h == 0 || canvas.is_some_and(|c| c != (w, h)) {
                return None;
            }
            return Some(Config { format: "webp", width: w, height: h });
        }
        i += 8 + len + (len & 1);
    }
    None
}
