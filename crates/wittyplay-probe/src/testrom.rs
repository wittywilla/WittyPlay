// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `test-rom`: writes a program for a console nobody has a game with a clear licence for. Each is a
//! few instructions, written here by hand, that change what's on screen for as long as they run.
//! They exist so that a core can be seen working, and do nothing else.

use crate::flags::{Spec, parse};

const TEST_ROM_FLAGS: &[Spec] = &[Spec::text("console", "", "a7800 or dc"), Spec::text("o", "", "the file to write: .a78 or .elf")];

/// Writes a test program.
pub fn testrom(args: &[String]) -> Result<(), String> {
    let p = parse("test-rom", &[TEST_ROM_FLAGS], args)?;
    let out = p.text("o");
    if out.is_empty() {
        return Err("-o is needed".into());
    }
    let console = p.text("console");
    let bytes = match console.as_str() {
        "a7800" => a7800(),
        "dc" => sh4_elf(),
        _ => return Err(format!("no test program for {console:?}")),
    };
    std::fs::write(&out, bytes).map_err(|e| format!("{out}: {e}"))
}

/// Where the 16 KB cartridge's program starts in the machine's memory.
const A7800_ORIGIN: u16 = 0xC000;
/// The cartridge's size, not counting its header.
const A7800_SIZE: usize = 0x4000;
/// The cartridge's header.
const A7800_HEADER: usize = 128;

/// A 16 KB cartridge whose program steps the background colour once a frame.
pub fn a7800() -> Vec<u8> {
    // The display list list: 12 zones of 16 lines, all showing an empty display list. Only the
    // background colour is then left to show.
    let empty_list = A7800_ORIGIN + 0x100;
    let zones = A7800_ORIGIN + 0x110;
    let code: &[u8] = &[
        0x78, // sei
        0xD8, // cld
        0xA9,
        0x07, // lda #7
        0x85,
        0x01, // sta INPTCTRL: stay in 7800 mode
        0xA9,
        (zones >> 8) as u8, // lda #>zones
        0x85,
        0x2C, // sta DPPH
        0xA9,
        (zones & 0xFF) as u8, // lda #<zones
        0x85,
        0x30, // sta DPPL
        0xA9,
        0x40, // lda #$40
        0x85,
        0x3C, // sta CTRL: display lists on
        0xA2,
        0x00, // ldx #0
        // frame:
        0xE8, // inx
        0x86,
        0x20, // stx BACKGRND
        0xA5,
        0x28,
        0x10,
        0xFC, // until MSTAT says it's the vertical blank
        0xA5,
        0x28,
        0x30,
        0xFC, // until it's over
        0x4C,
        0x14,
        0xC0, // jmp frame
    ];
    let mut rom = vec![0u8; A7800_HEADER + A7800_SIZE];
    rom[0] = 1;
    rom[1..10].copy_from_slice(b"ATARI7800");
    rom[17..31].copy_from_slice(b"WittyPlay test");
    rom[49..53].copy_from_slice(&(A7800_SIZE as u32).to_be_bytes());
    rom[55] = 1; // joysticks
    rom[56] = 1;
    rom[100..128].copy_from_slice(b"ACTUAL CART DATA STARTS HERE");
    let image = &mut rom[A7800_HEADER..];
    image[..code.len()].copy_from_slice(code);
    let base = usize::from(zones - A7800_ORIGIN);
    for i in 0..12 {
        // 16 lines each
        image[base + i * 3..base + i * 3 + 3].copy_from_slice(&[0x0F, (empty_list >> 8) as u8, (empty_list & 0xFF) as u8]);
    }
    let rti = A7800_ORIGIN + 0x200;
    image[usize::from(rti - A7800_ORIGIN)] = 0x40;
    image[A7800_SIZE - 6..A7800_SIZE - 4].copy_from_slice(&rti.to_le_bytes()); // NMI
    image[A7800_SIZE - 4..A7800_SIZE - 2].copy_from_slice(&A7800_ORIGIN.to_le_bytes()); // reset
    image[A7800_SIZE - 2..].copy_from_slice(&rti.to_le_bytes()); // IRQ
    rom
}

/// Where the SH-4 program starts.
pub const DC_ENTRY: u32 = 0x8C01_0000;
const DC_FRAME_BUF: u32 = 0xA520_0000;
const DC_PIXELS: u32 = 640 * 480;
const EHDR_SIZE: usize = 52;
const PHDR_SIZE: usize = 32;
const TEXT_START: usize = EHDR_SIZE + PHDR_SIZE;
/// The machine type of an ELF file for an SH-4.
pub const MACHINE_SH: u16 = 42;
/// The names of the file's two sections, which the second one holds.
const NAMES: &[u8] = b"\x00.text\x00.shstrtab\x00";

/// Builds the SH-4 program: instructions are 16 bits, and a load from a literal is pc-relative:
/// `(pc & !3) + 4 + disp * 4`.
struct Sh4 {
    insns: Vec<u16>,
    literals: Vec<u32>,
    fixups: Vec<usize>,
}

impl Sh4 {
    fn load(&mut self, reg: u16, v: u32) {
        self.fixups.push(self.insns.len());
        self.insns.push(0xD000 | (reg << 8));
        self.literals.push(v);
    }

    fn set(&mut self, register: u32, v: u32) {
        self.load(4, register);
        self.load(5, v);
        self.insns.push(0x2452); // mov.l r5,@r4
    }

    /// The program's bytes: the instructions, then the literals they load.
    fn finish(mut self) -> Vec<u8> {
        if !self.insns.len().is_multiple_of(2) {
            self.insns.push(0x0009);
        }
        for (i, &at) in self.fixups.iter().enumerate() {
            let pc = at * 2;
            let pool = self.insns.len() * 2 + i * 4;
            self.insns[at] |= ((pool - ((pc & !3) + 4)) / 4) as u16;
        }
        let mut text = Vec::with_capacity(self.insns.len() * 2 + self.literals.len() * 4);
        for i in &self.insns {
            text.extend_from_slice(&i.to_le_bytes());
        }
        for v in &self.literals {
            text.extend_from_slice(&v.to_le_bytes());
        }
        text
    }
}

/// An ELF file for the SH-4 whose program fills the frame buffer with a value that keeps going up.
pub fn sh4_elf() -> Vec<u8> {
    let mut a = Sh4 { insns: Vec::new(), literals: Vec::new(), fixups: Vec::new() };
    // Turn the picture on: 640x480 at the start of the frame buffer, in RGB565.
    a.set(0xA05F_8050, 0x0020_0000); // FB_R_SOF1
    a.set(0xA05F_805C, (1 << 20) | (479 << 10) | 319); // FB_R_SIZE
    a.set(0xA05F_8044, 1 | (1 << 2)); // FB_R_CTRL
    a.set(0xA05F_80E8, 0); // VO_CONTROL: not blanked
    let start = a.insns.len();
    a.load(1, DC_FRAME_BUF);
    a.load(2, DC_PIXELS);
    a.insns.push(0x7301); // add #1,r3
    let top = a.insns.len();
    a.insns.extend_from_slice(&[0x2131, 0x7102, 0x4210]); // mov.w r3,@r1; add #2,r1; dt r2
    let back = top as i64 - a.insns.len() as i64 - 2;
    a.insns.push(0x8B00 | u16::from(back as i8 as u8)); // bf loop
    let to_start = start as i64 - a.insns.len() as i64 - 2;
    a.insns.push(0xA000 | (to_start as u16 & 0xFFF)); // bra start
    a.insns.push(0x0009); // nop, in its delay slot
    let text = a.finish();

    let text_len = text.len() as u32;
    let mut body = text;
    body.extend_from_slice(NAMES);
    while !body.len().is_multiple_of(4) {
        body.push(0);
    }
    let shoff = (TEXT_START + body.len()) as u32;
    let section = |name: u32, kind: u32, flags: u32, addr: u32, off: u32, size: u32| {
        let mut sh = [0u8; 40];
        for (at, v) in [(0, name), (4, kind), (8, flags), (12, addr), (16, off), (20, size), (32, 4)] {
            sh[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        sh
    };
    body.extend_from_slice(&[0u8; 40]);
    body.extend_from_slice(&section(1, 1, 6, DC_ENTRY, TEXT_START as u32, text_len));
    body.extend_from_slice(&section(7, 3, 0, 0, TEXT_START as u32 + text_len, NAMES.len() as u32));

    let mut h = vec![0u8; TEXT_START];
    h[..4].copy_from_slice(b"\x7fELF");
    h[4..7].copy_from_slice(&[1, 1, 1]); // 32-bit, little-endian, version 1
    let put16 = |h: &mut [u8], at: usize, v: u16| h[at..at + 2].copy_from_slice(&v.to_le_bytes());
    put16(&mut h, 16, 2); // an executable
    put16(&mut h, 18, MACHINE_SH);
    put16(&mut h, 40, EHDR_SIZE as u16);
    put16(&mut h, 42, PHDR_SIZE as u16);
    put16(&mut h, 44, 1);
    put16(&mut h, 46, 40);
    put16(&mut h, 48, 3);
    put16(&mut h, 50, 2);
    let put32 = |h: &mut [u8], at: usize, v: u32| h[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put32(&mut h, 20, 1);
    put32(&mut h, 24, DC_ENTRY);
    put32(&mut h, 28, EHDR_SIZE as u32);
    put32(&mut h, 32, shoff);
    // The one program header: load this.
    for (at, v) in [(0, 1), (4, TEXT_START as u32), (8, DC_ENTRY), (12, DC_ENTRY), (16, text_len), (20, text_len), (24, 7), (28, 4)] {
        put32(&mut h, EHDR_SIZE + at, v);
    }
    h.extend_from_slice(&body);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le32(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    fn le16(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
    }

    #[test]
    fn the_cartridge_has_its_header_its_program_and_its_vectors() {
        let r = a7800();
        assert_eq!(r.len(), 128 + 0x4000);
        assert_eq!(r[0], 1);
        assert_eq!(&r[1..10], b"ATARI7800");
        assert_eq!(&r[17..31], b"WittyPlay test");
        assert_eq!(u32::from_be_bytes(r[49..53].try_into().unwrap()), 0x4000);
        assert_eq!(&r[100..128], b"ACTUAL CART DATA STARTS HERE");
        let image = &r[128..];
        assert_eq!(image[0], 0x78, "the program starts with sei");
        assert_eq!(&image[0x4000 - 6..], &[0x00, 0xC2, 0x00, 0xC0, 0x00, 0xC2], "NMI, reset, IRQ");
        assert_eq!(image[0x200], 0x40, "an rti where the interrupts go");
    }

    #[test]
    fn the_cartridges_program_jumps_back_to_its_own_frame_loop_and_names_its_zones() {
        let image = &a7800()[128..];
        // Find the jmp and see that it lands on the inx that starts the loop.
        let jmp = image.iter().position(|&b| b == 0x4C).unwrap();
        let to = usize::from(u16::from_le_bytes([image[jmp + 1], image[jmp + 2]]) - 0xC000);
        assert_eq!(image[to], 0xE8);
        // The program points at the zone table, whose twelve entries each name the empty list.
        assert_eq!((image[7], image[11]), (0xC1, 0x10));
        for i in 0..12 {
            assert_eq!(&image[0x110 + i * 3..0x110 + i * 3 + 3], &[0x0F, 0xC1, 0x00]);
        }
        assert_eq!(&image[0x110 + 36..0x110 + 40], &[0, 0, 0, 0], "and no more");
    }

    #[test]
    fn the_elf_is_an_sh4_executable_whose_headers_agree_with_its_body() {
        let e = sh4_elf();
        assert_eq!(&e[..4], b"\x7fELF");
        assert_eq!(le16(&e, 16), 2);
        assert_eq!(le16(&e, 18), MACHINE_SH);
        assert_eq!(le32(&e, 24), DC_ENTRY);
        let (shoff, shnum) = (le32(&e, 32) as usize, usize::from(le16(&e, 48)));
        assert_eq!(e.len(), shoff + shnum * 40, "the section headers end the file");
        // The program header and the text section both say where the program is and how long.
        let (off, size) = (le32(&e, 52 + 4) as usize, le32(&e, 52 + 16) as usize);
        assert_eq!(off, 84);
        assert_eq!(le32(&e, 52 + 8), DC_ENTRY);
        let text_header = shoff + 40;
        assert_eq!((le32(&e, text_header + 16) as usize, le32(&e, text_header + 20) as usize), (off, size));
        let names = shoff + 80;
        assert_eq!(le32(&e, names + 16) as usize, off + size, "the names follow the program");
        let at = le32(&e, names + 16) as usize;
        assert_eq!(&e[at..at + NAMES.len()], NAMES);
    }

    #[test]
    fn every_literal_the_sh4_program_loads_is_found_where_the_instruction_says() {
        let e = sh4_elf();
        let (off, size) = (84usize, le32(&e, 52 + 16) as usize);
        let text = &e[off..off + size];
        let mut loaded = Vec::new();
        let mut at = 0;
        while at + 2 <= text.len() {
            let w = u16::from_le_bytes([text[at], text[at + 1]]);
            if w & 0xF000 == 0xD000 {
                let addr = (at & !3) + 4 + usize::from(w & 0xFF) * 4;
                loaded.push((usize::from((w >> 8) & 0xF), le32(text, addr)));
            }
            at += 2;
        }
        assert_eq!(
            loaded,
            vec![
                (4, 0xA05F_8050),
                (5, 0x0020_0000),
                (4, 0xA05F_805C),
                (5, (1 << 20) | (479 << 10) | 319),
                (4, 0xA05F_8044),
                (5, 5),
                (4, 0xA05F_80E8),
                (5, 0),
                (1, DC_FRAME_BUF),
                (2, 640 * 480),
            ]
        );
    }

    #[test]
    fn the_loops_branches_land_on_the_loop_and_on_the_start() {
        let e = sh4_elf();
        let size = le32(&e, 52 + 16) as usize;
        let text = &e[84..84 + size];
        let words: Vec<u16> = text.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let bf = words.iter().position(|&w| w & 0xFF00 == 0x8B00).unwrap();
        let target = bf as i64 + 2 + i64::from(words[bf] as u8 as i8);
        assert_eq!(words[target as usize], 0x2131, "bf goes to the store");
        let bra = bf + 1;
        assert_eq!(words[bra] & 0xF000, 0xA000);
        let disp = i64::from(((words[bra] & 0xFFF) << 4) as i16 >> 4);
        let start = bra as i64 + 2 + disp;
        assert_eq!(words[start as usize] & 0xF000, 0xD000, "bra goes back to the loads before the loop");
        assert_eq!(words[bra + 1], 0x0009, "a nop sits in the delay slot");
    }

    #[test]
    fn the_command_needs_an_output_and_a_known_console() {
        assert_eq!(testrom(&[]).unwrap_err(), "-o is needed");
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("x").to_string_lossy().into_owned();
        let err = testrom(&["-console".into(), "zx".into(), "-o".into(), f.clone()]).unwrap_err();
        assert_eq!(err, "no test program for \"zx\"");
        testrom(&["-console".into(), "a7800".into(), "-o".into(), f.clone()]).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), a7800());
        testrom(&["-console".into(), "dc".into(), "-o".into(), f.clone()]).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), sh4_elf());
    }
}
