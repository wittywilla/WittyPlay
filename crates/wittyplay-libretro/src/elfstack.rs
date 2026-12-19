// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A library can say it wants the stack to be executable. Almost none means it: the mark comes
//! from one assembly file that left out a line saying it doesn't, and it makes the whole library
//! and the process it joins that much easier to attack. Since version 2.41, glibc refuses to load
//! such a library at all, so a core built that way can't start on a current Linux. This finds the
//! mark, so that the core can be loaded without it.

use std::io;

const ELF_CLASS32: u8 = 1;
const ELF_CLASS64: u8 = 2;

/// The program header type that holds the stack's flags.
pub(crate) const PT_GNU_STACK: u32 = 0x6474_e551;
const PF_EXEC: u32 = 1;

/// A real library has about a dozen program headers.
const MAX_PROGRAM_HEADERS: u64 = 256;

/// How a file orders its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    Little,
    Big,
}

impl Order {
    fn u16(self, b: &[u8]) -> u16 {
        let a = [b[0], b[1]];
        match self {
            Order::Little => u16::from_le_bytes(a),
            Order::Big => u16::from_be_bytes(a),
        }
    }

    fn u32(self, b: &[u8]) -> u32 {
        let a = [b[0], b[1], b[2], b[3]];
        match self {
            Order::Little => u32::from_le_bytes(a),
            Order::Big => u32::from_be_bytes(a),
        }
    }

    fn u64(self, b: &[u8]) -> u64 {
        let mut a = [0u8; 8];
        a.copy_from_slice(&b[..8]);
        match self {
            Order::Little => u64::from_le_bytes(a),
            Order::Big => u64::from_be_bytes(a),
        }
    }

    fn put_u32(self, b: &mut [u8], v: u32) {
        let a = match self {
            Order::Little => v.to_le_bytes(),
            Order::Big => v.to_be_bytes(),
        };
        b[..4].copy_from_slice(&a);
    }
}

/// Reading a file at an offset, as `io.ReaderAt` does.
pub(crate) trait ReadAt {
    /// Reads at most `buf.len()` bytes from `offset`; fewer only at the end of the file.
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize>;
}

impl ReadAt for [u8] {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        let Ok(start) = usize::try_from(offset) else { return Ok(0) };
        if start >= self.len() {
            return Ok(0);
        }
        let n = buf.len().min(self.len() - start);
        buf[..n].copy_from_slice(&self[start..start + n]);
        Ok(n)
    }
}

#[cfg(unix)]
impl ReadAt for std::fs::File {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(self, buf, offset)
    }
}

/// Reads until `buf` is full or the file ends; says how many bytes came.
fn read_full(f: &(impl ReadAt + ?Sized), buf: &mut [u8], offset: u64) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match f.read_at(&mut buf[got..], offset + got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

/// Where in an ELF file the flags are that ask for an executable stack, when they do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StackMark {
    /// The offset of the 32-bit flags word.
    pub flags_at: u64,
    /// How the file orders its bytes.
    pub order: Order,
}

/// Says where in an ELF file the flags are that ask for an executable stack, when they do. A
/// library with no such header at all is left to whoever loads it. A file that isn't ELF, or is
/// damaged, isn't asking for anything, and the loader says what's wrong with it.
pub(crate) fn exec_stack_mark(f: &(impl ReadAt + ?Sized)) -> Option<StackMark> {
    let mut h = [0u8; 64];
    // A file shorter than a header is read as far as it goes, and the rest as zeros.
    read_full(f, &mut h, 0).ok()?;
    if &h[..4] != b"\x7fELF" {
        return None;
    }
    let order = match h[5] {
        1 => Order::Little,
        2 => Order::Big,
        _ => return None,
    };
    let (at, size, count, flags_offset) = match h[4] {
        ELF_CLASS64 => {
            let size = u64::from(order.u16(&h[54..]));
            if size < 56 {
                return None;
            }
            (order.u64(&h[32..]), size, u64::from(order.u16(&h[56..])), 4)
        }
        ELF_CLASS32 => {
            let size = u64::from(order.u16(&h[42..]));
            if size < 32 {
                return None;
            }
            (u64::from(order.u32(&h[28..])), size, u64::from(order.u16(&h[44..])), 24)
        }
        _ => return None,
    };
    // A header offset past the largest signed 64-bit number is damage, not a library.
    if at == 0 || at > i64::MAX as u64 || count > MAX_PROGRAM_HEADERS {
        return None;
    }
    let mut p = [0u8; 4];
    for i in 0..count {
        let head = at + i * size;
        if read_full(f, &mut p, head).ok()? < 4 {
            return None;
        }
        if order.u32(&p) != PT_GNU_STACK {
            continue;
        }
        if read_full(f, &mut p, head + flags_offset).ok()? < 4 {
            return None;
        }
        if order.u32(&p) & PF_EXEC == 0 {
            return None;
        }
        return Some(StackMark { flags_at: head + flags_offset, order });
    }
    None
}

/// Takes the mark off a copy of a library held in memory.
pub(crate) fn clear_exec_stack(b: &mut [u8], flags_at: u64, order: Order) -> Result<(), String> {
    let Some(end) = flags_at.checked_add(4) else {
        return Err("the library is shorter than its headers say".into());
    };
    if end > b.len() as u64 {
        return Err("the library is shorter than its headers say".into());
    }
    let at = flags_at as usize;
    let v = order.u32(&b[at..]) & !PF_EXEC;
    order.put_u32(&mut b[at..], v);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The headers of a library, with a program header for each type given, and every one's
    /// flags set as asked.
    pub(crate) fn fake_elf(class: u8, order: Order, flags: u32, types: &[u32]) -> Vec<u8> {
        let mut b = vec![0u8; 0x1000];
        b[..4].copy_from_slice(b"\x7fELF");
        b[4] = class;
        b[5] = if order == Order::Big { 2 } else { 1 };
        let put16 = |b: &mut [u8], at: usize, v: u16| {
            b[at..at + 2].copy_from_slice(&if order == Order::Big { v.to_be_bytes() } else { v.to_le_bytes() });
        };
        const PHOFF: usize = 0x40;
        if class == ELF_CLASS64 {
            let v = PHOFF as u64;
            b[32..40].copy_from_slice(&if order == Order::Big { v.to_be_bytes() } else { v.to_le_bytes() });
            put16(&mut b, 54, 56);
            put16(&mut b, 56, types.len() as u16);
            for (i, t) in types.iter().enumerate() {
                order.put_u32(&mut b[PHOFF + i * 56..], *t);
                order.put_u32(&mut b[PHOFF + i * 56 + 4..], flags);
            }
            return b;
        }
        order.put_u32(&mut b[28..], PHOFF as u32);
        put16(&mut b, 42, 32);
        put16(&mut b, 44, types.len() as u16);
        for (i, t) in types.iter().enumerate() {
            order.put_u32(&mut b[PHOFF + i * 32..], *t);
            order.put_u32(&mut b[PHOFF + i * 32 + 24..], flags);
        }
        b
    }

    fn count_differing(a: &[u8], b: &[u8]) -> usize {
        a.iter().zip(b).filter(|(x, y)| x != y).count()
    }

    #[test]
    fn exec_stack_mark_finds_the_flags() {
        const LOAD: u32 = 1;
        let le = Order::Little;
        let be = Order::Big;
        let cut = {
            let mut v = fake_elf(ELF_CLASS64, le, 7, &[LOAD, PT_GNU_STACK]);
            v.truncate(0x50);
            v
        };
        let cases: Vec<(&str, Vec<u8>, bool)> = vec![
            ("64-bit asking", fake_elf(ELF_CLASS64, le, 7, &[LOAD, PT_GNU_STACK]), true),
            ("64-bit not asking", fake_elf(ELF_CLASS64, le, 6, &[LOAD, PT_GNU_STACK]), false),
            ("32-bit asking", fake_elf(ELF_CLASS32, le, 7, &[LOAD, PT_GNU_STACK]), true),
            ("32-bit not asking", fake_elf(ELF_CLASS32, le, 6, &[LOAD, PT_GNU_STACK]), false),
            ("big-endian asking", fake_elf(ELF_CLASS64, be, 7, &[PT_GNU_STACK]), true),
            ("no stack header", fake_elf(ELF_CLASS64, le, 7, &[LOAD, LOAD]), false),
            ("not ELF", b"MZ this is something else".to_vec(), false),
            ("empty", Vec::new(), false),
            ("cut short", cut, false),
        ];
        for (name, data, wanted) in cases {
            let mark = exec_stack_mark(data.as_slice());
            assert_eq!(mark.is_some(), wanted, "{name}: wanted = {}, expected {wanted}", mark.is_some());
            let Some(mark) = mark else { continue };
            let mut out = data.clone();
            clear_exec_stack(&mut out, mark.flags_at, mark.order).unwrap();
            assert!(exec_stack_mark(out.as_slice()).is_none(), "{name}: it still asks after the mark came off");
            assert_eq!(count_differing(&data, &out), 1, "{name}: only the one bit should change");
        }
        // A header table that claims to be huge isn't followed.
        let mut huge = fake_elf(ELF_CLASS64, le, 7, &[LOAD]);
        huge[56..58].copy_from_slice(&0xFFFFu16.to_le_bytes());
        assert!(exec_stack_mark(huge.as_slice()).is_none(), "followed a program header count of 65535");
        assert!(clear_exec_stack(&mut [0u8; 4], 8, le).is_err(), "cleared past the end of the file");
    }
}
