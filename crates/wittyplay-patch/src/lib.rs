//! Applies a person's own IPS and BPS patch files to a copy of a game. A patch is an untrusted
//! file, so every length is checked before it's used and the output's size is limited before any
//! memory is set aside.

use std::fmt;

/// The largest patch file accepted.
pub const MAX_PATCH: usize = 64 << 20;
/// The largest game a patch may produce.
pub const MAX_OUTPUT: usize = 512 << 20;
/// How much an IPS patch may write, counting a place each time.
const MAX_IPS_WORK: usize = 2 * MAX_OUTPUT;

/// Kind name of an IPS patch.
pub const IPS: &str = "ips";
/// Kind name of a BPS patch.
pub const BPS: &str = "bps";

/// Why a patch could not be used. `Display` gives the words a person sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The patch was made for a different copy of the game.
    Source,
    /// Any other refusal, with its message.
    Other(String),
}

/// `ErrSource` of the Go: the patch was made for a different copy of the game.
pub const ERR_SOURCE: Error = Error::Source;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Source => f.write_str("this patch was made for a different version of this game"),
            Error::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

fn err<T>(s: &str) -> Result<T, Error> {
    Err(Error::Other(s.to_string()))
}

/// Says what kind of patch a file is (`"ips"` or `"bps"`), checking enough of it to refuse a file
/// that only starts like one.
pub fn detect(p: &[u8]) -> Result<&'static str, Error> {
    if p.len() > MAX_PATCH {
        return Err(Error::Other(format!("this patch is too large: {} MB at most", MAX_PATCH >> 20)));
    }
    if p.starts_with(b"PATCH") {
        apply_ips(&[], p, true)?;
        return Ok(IPS);
    }
    if p.starts_with(b"BPS1") {
        check_bps(p)?;
        return Ok(BPS);
    }
    err("this isn't an IPS or BPS patch")
}

/// Patches a copy of a game, never the original.
pub fn apply(game: &[u8], p: &[u8]) -> Result<Vec<u8>, Error> {
    if detect(p)? == IPS { apply_ips(game, p, false) } else { apply_bps(game, p) }
}

const IPS_BAD: &str = "this IPS patch is damaged";

fn apply_ips(game: &[u8], p: &[u8], dry: bool) -> Result<Vec<u8>, Error> {
    const EOF: usize = 0x454f46;
    let mut out: Vec<u8> = if dry { Vec::new() } else { game.to_vec() };
    let mut work = 0usize;
    let mut grow = |out: &mut Vec<u8>, end: usize, n: usize| -> Result<(), Error> {
        if end > MAX_OUTPUT {
            return err("this patch would make the game too large");
        }
        work += n;
        if work > MAX_IPS_WORK {
            return err("this patch writes far more than a game holds, so it isn't one to trust");
        }
        if !dry && end > out.len() {
            out.resize(end, 0);
        }
        Ok(())
    };
    let mut i = 5;
    loop {
        if i + 3 > p.len() {
            return err(IPS_BAD);
        }
        let off = (p[i] as usize) << 16 | (p[i + 1] as usize) << 8 | p[i + 2] as usize;
        i += 3;
        if off == EOF {
            break;
        }
        if i + 2 > p.len() {
            return err(IPS_BAD);
        }
        let n = (p[i] as usize) << 8 | p[i + 1] as usize;
        i += 2;
        if n == 0 {
            // a run
            if i + 3 > p.len() {
                return err(IPS_BAD);
            }
            let run = (p[i] as usize) << 8 | p[i + 1] as usize;
            let v = p[i + 2];
            i += 3;
            if run == 0 {
                return err(IPS_BAD);
            }
            grow(&mut out, off + run, run)?;
            if !dry {
                out[off..off + run].fill(v);
            }
            continue;
        }
        if i + n > p.len() {
            return err(IPS_BAD);
        }
        grow(&mut out, off + n, n)?;
        if !dry {
            out[off..off + n].copy_from_slice(&p[i..i + n]);
        }
        i += n;
    }
    match p.len() - i {
        0 => {}
        3 => {
            let size = (p[i] as usize) << 16 | (p[i + 1] as usize) << 8 | p[i + 2] as usize;
            if !dry && size <= out.len() {
                out.truncate(size);
            }
        }
        _ => return err(IPS_BAD),
    }
    Ok(out)
}

/// Reads BPS's variable-length numbers, whose ends are checked at every step.
struct BpsReader<'a> {
    p: &'a [u8],
    i: usize,
}

impl BpsReader<'_> {
    fn number(&mut self) -> Option<u64> {
        let (mut v, mut shift) = (0u64, 1u64);
        for _ in 0..9 {
            let b = *self.p.get(self.i)?;
            self.i += 1;
            v = v.wrapping_add(u64::from(b & 0x7f).wrapping_mul(shift));
            if b & 0x80 != 0 {
                return if v < 1 << 62 { Some(v) } else { None };
            }
            shift <<= 7;
            v = v.wrapping_add(shift);
        }
        None
    }
}

const BPS_BAD: &str = "this BPS patch is damaged";

fn crc(b: &[u8]) -> u32 {
    crc32fast::hash(b)
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn check_bps(p: &[u8]) -> Result<(), Error> {
    if p.len() < 4 + 3 + 12 {
        return err(BPS_BAD);
    }
    if crc(&p[..p.len() - 4]) != le32(&p[p.len() - 4..]) {
        return err("this BPS patch is damaged: its checksum doesn't match");
    }
    let mut r = BpsReader { p: &p[..p.len() - 12], i: 4 };
    let (a, b) = (r.number(), r.number());
    let (Some(_), Some(target)) = (a, b) else {
        return err(BPS_BAD);
    };
    if target > MAX_OUTPUT as u64 {
        return err("this patch would make the game too large");
    }
    Ok(())
}

fn apply_bps(game: &[u8], p: &[u8]) -> Result<Vec<u8>, Error> {
    let bad = || Error::Other(BPS_BAD.to_string());
    let foot = &p[p.len() - 12..];
    let src_crc = le32(foot);
    let dst_crc = le32(&foot[4..]);
    let mut r = BpsReader { p: &p[..p.len() - 12], i: 4 };
    let (a, b, c) = (r.number(), r.number(), r.number());
    let (Some(src_size), Some(dst_size), Some(meta_size)) = (a, b, c) else {
        return Err(bad());
    };
    if dst_size > MAX_OUTPUT as u64 || meta_size > (r.p.len() - r.i) as u64 {
        return Err(bad());
    }
    r.i += meta_size as usize;
    if src_size != game.len() as u64 || crc(game) != src_crc {
        return Err(Error::Source);
    }
    let mut out = vec![0u8; dst_size as usize];
    let mut o = 0usize;
    let (mut src_rel, mut dst_rel) = (0i64, 0i64);
    while r.i < r.p.len() {
        let cmd = r.number().ok_or_else(bad)?;
        let length = (cmd >> 2) + 1;
        if length > dst_size - o as u64 {
            return Err(bad());
        }
        let n = length as usize;
        match cmd & 3 {
            0 => {
                if o as u64 + length > game.len() as u64 {
                    return Err(bad());
                }
                out[o..o + n].copy_from_slice(&game[o..o + n]);
            }
            1 => {
                if n > r.p.len() - r.i {
                    return Err(bad());
                }
                out[o..o + n].copy_from_slice(&r.p[r.i..r.i + n]);
                r.i += n;
            }
            kind => {
                let off = r.number().ok_or_else(bad)?;
                let mut delta = (off >> 1) as i64;
                if off & 1 != 0 {
                    delta = -delta;
                }
                if kind == 2 {
                    let next = src_rel + delta;
                    if next < 0 || next + n as i64 > game.len() as i64 {
                        return Err(bad());
                    }
                    let next = next as usize;
                    out[o..o + n].copy_from_slice(&game[next..next + n]);
                    src_rel = (next + n) as i64;
                } else {
                    let next = dst_rel + delta;
                    if next < 0 || next >= o as i64 || next + n as i64 > out.len() as i64 {
                        return Err(bad());
                    }
                    let next = next as usize;
                    // May overlap on purpose: it repeats what was just written.
                    for k in 0..n {
                        out[o + k] = out[next + k];
                    }
                    dst_rel = (next + n) as i64;
                }
            }
        }
        o += n;
    }
    if o as u64 != dst_size || crc(&out) != dst_crc {
        return err("this patch didn't produce what it should have, so it wasn't used");
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
