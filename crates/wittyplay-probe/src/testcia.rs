// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `test-cia`: writes a 3DS program and an install package holding it, made here from nothing but
//! this file: a few hand-assembled instructions that draw on the top screen, in a new shade every
//! frame, so that time passing can be seen. There's no key in it and no encryption, and its NoCrypto
//! flag says so. It exists to prove that a truly plain package plays from end to end, on any
//! machine, without needing anyone's game or anyone's tools.

use sha2::{Digest, Sha256};

use crate::flags::{Spec, parse};

const TEST_CIA_FLAGS: &[Spec] = &[
    Spec::text("o", "", "the package to write, with a .cia name"),
    Spec::on(
        "still-marked",
        "false",
        "write the package as one that had its encryption taken off and kept its ticket: contents marked encrypted, a title key field filled in",
    ),
];

/// Writes a test package.
pub fn testcia(args: &[String]) -> Result<(), String> {
    let p = parse("test-cia", &[TEST_CIA_FLAGS], args)?;
    let out = p.text("o");
    if out.is_empty() {
        return Err("-o is needed".into());
    }
    let program = build_ncch(TEST_PROGRAM_ID);
    let key = if p.is_on("still-marked") { Some(random_key()?) } else { None };
    std::fs::write(&out, build_cia(&program, TEST_PROGRAM_ID, key)).map_err(|e| format!("{out}: {e}"))
}

/// A field that is a key to nothing.
fn random_key() -> Result<[u8; 16], String> {
    let mut k = [0u8; 16];
    getrandom::fill(&mut k).map_err(|e| e.to_string())?;
    Ok(k)
}

/// The package's title.
pub const TEST_PROGRAM_ID: u64 = 0x0004_0000_0FF3_F000;
const PAGE_SIZE: usize = 0x1000;
const TEXT_ADDRESS: u32 = 0x0010_0000;

/// Assembles the little that the test program needs. An instruction is the 32-bit word the ARM
/// architecture manual gives for it, with its condition "always".
#[derive(Default)]
struct ArmAsm {
    words: Vec<u32>,
    labels: Vec<(&'static str, usize)>,
    /// A branch at this word goes to this label.
    jumps: Vec<(usize, &'static str)>,
    /// A load from the literal pool at this word.
    loads: Vec<(usize, u32)>,
}

const R0: u32 = 0;
const R1: u32 = 1;
const R7: u32 = 7;
const R8: u32 = 8;
const R9: u32 = 9;
const R10: u32 = 10;

impl ArmAsm {
    fn emit(&mut self, w: u32) {
        self.words.push(w);
    }

    fn label(&mut self, name: &'static str) {
        self.labels.push((name, self.words.len()));
    }

    fn svc(&mut self, n: u32) {
        self.emit(0xEF00_0000 | n);
    }

    /// Up to 255.
    fn mov_imm(&mut self, d: u32, imm: u32) {
        self.emit(0xE3A0_0000 | (d << 12) | imm);
    }

    fn add_imm(&mut self, d: u32, n: u32, imm: u32) {
        self.emit(0xE280_0000 | (n << 16) | (d << 12) | imm);
    }

    fn and_imm(&mut self, d: u32, n: u32, imm: u32) {
        self.emit(0xE200_0000 | (n << 16) | (d << 12) | imm);
    }

    fn subs_imm(&mut self, d: u32, n: u32, imm: u32) {
        self.emit(0xE250_0000 | (n << 16) | (d << 12) | imm);
    }

    /// `strb d,[base],#1`
    fn strb_next(&mut self, d: u32, base: u32) {
        self.emit(0xE4C0_0001 | (base << 16) | (d << 12));
    }

    /// `ldr d,[pc,#later]`
    fn constant(&mut self, d: u32, v: u32) {
        self.loads.push((self.words.len(), v));
        self.emit(0xE59F_0000 | (d << 12));
    }

    fn branch(&mut self, cond: u32, to: &'static str) {
        self.jumps.push((self.words.len(), to));
        self.emit(((cond << 28) & 0xF000_0000) | 0x0A00_0000);
    }

    /// Lays the constants out after the code and fills in what refers to them.
    fn finish(mut self) -> Vec<u8> {
        let mut pool = Vec::new();
        for &(i, v) in &self.loads {
            let at = self.words.len() + pool.len();
            pool.push(v);
            self.words[i] |= (((at - i - 2) * 4) as u32) & 0xFFF;
        }
        for &(i, to) in &self.jumps {
            let target = self.labels.iter().find(|(n, _)| *n == to).map_or(0, |&(_, w)| w);
            self.words[i] |= ((target as i64 - i as i64 - 2) as u32) & 0xFF_FFFF;
        }
        self.words.iter().chain(&pool).flat_map(|w| w.to_le_bytes()).collect()
    }
}

const SVC_SLEEP_THREAD: u32 = 0x0A;
/// The top screen, three bytes a pixel.
const SCREEN_BYTES: u32 = 240 * 400 * 3;
const VRAM_VIRTUAL: u32 = 0x1F00_0000;
/// Where the top screen's picture is until a program says otherwise, in video memory.
const TOP_SCREEN: u32 = VRAM_VIRTUAL + 0x1E_6000;

/// Does this forever: fills the top screen with a shade that goes up by one, and sleeps for a frame.
/// It asks nothing of the system's services.
pub fn test_program() -> Vec<u8> {
    let mut a = ArmAsm::default();
    a.mov_imm(R7, 0);
    a.label("frame");
    a.add_imm(R7, R7, 1);
    a.and_imm(R10, R7, 0xFF);
    a.constant(R8, TOP_SCREEN);
    a.constant(R9, SCREEN_BYTES);
    a.label("fill");
    a.strb_next(R10, R8); // a byte at a time, as not every core takes more at once here
    a.subs_imm(R9, R9, 1);
    a.branch(1, "fill"); // not yet zero
    a.constant(R0, 16_666_667);
    a.mov_imm(R1, 0);
    a.svc(SVC_SLEEP_THREAD);
    a.branch(14, "frame"); // always
    a.finish()
}

fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

/// Lays out a program the way a console expects to find one: a header saying there's no
/// encryption, an extended header, and a file system holding the code.
pub fn build_ncch(program_id: u64) -> Vec<u8> {
    const HEADER_SIZE: usize = 0x200;
    const EX_SIZE: usize = 0x800;
    const EXEFS_HEAD: usize = 0x200;
    let ro_address = TEXT_ADDRESS + PAGE_SIZE as u32;
    let data_address = ro_address + PAGE_SIZE as u32;
    let text = test_program();
    assert!(text.len() <= PAGE_SIZE, "the test program has outgrown its page");
    let mut code = vec![0u8; 3 * PAGE_SIZE];
    code[..text.len()].copy_from_slice(&text);

    let mut ex = vec![0u8; EX_SIZE];
    ex[..5].copy_from_slice(b"WTEST");
    ex[0xD] = 0x02; // an SD card title, with its code not compressed
    fn segment(ex: &mut [u8], at: usize, addr: u32) {
        put32(ex, at, addr);
        put32(ex, at + 4, 1);
        put32(ex, at + 8, PAGE_SIZE as u32);
    }
    segment(&mut ex, 0x10, TEXT_ADDRESS);
    put32(&mut ex, 0x1C, 0x4000); // stack
    segment(&mut ex, 0x20, ro_address);
    segment(&mut ex, 0x30, data_address);
    put64(&mut ex, 0x1C8, program_id); // jump id
    put64(&mut ex, 0x200, program_id);
    put32(&mut ex, 0x208, 2); // core version
    ex[0x20F] = 0x30; // priority
    // Every system call, then the video memory as a mapped range.
    let caps = 0x370;
    for i in 0..8u32 {
        put32(&mut ex, caps + i as usize * 4, 0xF000_0000 | (i << 24) | 0xFF_FFFF);
    }
    put32(&mut ex, caps + 8 * 4, 0xFF80_0000 | (VRAM_VIRTUAL >> 12));
    put32(&mut ex, caps + 9 * 4, 0xFF80_0000 | ((VRAM_VIRTUAL + 0x60_0000) >> 12));
    for i in 10..28 {
        put32(&mut ex, caps + i * 4, 0xFFFF_FFFF);
    }
    ex.copy_within(0x200..0x400, 0x400 + 0x200); // the access descriptor repeats what's granted

    let mut exefs = vec![0u8; EXEFS_HEAD + code.len()];
    exefs[..5].copy_from_slice(b".code");
    put32(&mut exefs, 12, code.len() as u32);
    exefs[EXEFS_HEAD..].copy_from_slice(&code);
    exefs[EXEFS_HEAD - 32..EXEFS_HEAD].copy_from_slice(&Sha256::digest(&code));

    let total = (HEADER_SIZE + EX_SIZE + exefs.len()).next_multiple_of(0x200);
    let mut b = vec![0u8; total];
    b[0x100..0x104].copy_from_slice(b"NCCH");
    put32(&mut b, 0x104, (total / 0x200) as u32);
    put64(&mut b, 0x108, program_id);
    b[0x110..0x112].copy_from_slice(b"00");
    put16(&mut b, 0x112, 2);
    put64(&mut b, 0x118, program_id);
    b[0x150..0x15A].copy_from_slice(b"CTR-P-WTST");
    put32(&mut b, 0x180, 0x400);
    b[0x188 + 4] = 1; // made for the original 3DS
    b[0x188 + 5] = 0x03; // a program
    b[0x188 + 7] = 0x02 | 0x04; // no file system of its own, and NoCrypto
    put32(&mut b, 0x1A0, ((HEADER_SIZE + EX_SIZE) / 0x200) as u32);
    put32(&mut b, 0x1A4, (exefs.len() / 0x200) as u32);
    put32(&mut b, 0x1A8, (EXEFS_HEAD / 0x200) as u32);
    b[HEADER_SIZE..HEADER_SIZE + EX_SIZE].copy_from_slice(&ex);
    b[HEADER_SIZE + EX_SIZE..HEADER_SIZE + EX_SIZE + exefs.len()].copy_from_slice(&exefs);
    b
}

/// The pieces of a package's layout, in bytes.
pub const HEAD_LEN: usize = 0x2020;
/// The certificate chain's length.
pub const CERT_LEN: usize = 0xA00;
/// The ticket's length.
pub const TIK_LEN: usize = 0x350;
/// What a signature takes before the body, for the kind this package uses.
pub const SIG_SKIP: usize = 0x140;
/// The table of contents' length.
pub const TMD_LEN: usize = SIG_SKIP + 0xC4 + 64 * 0x24 + 0x30;
/// The meta section's length.
pub const META_LEN: usize = 0x400 + 0x36C0;
const RSA_SIG: u32 = 0x10004;

fn pad64(b: &mut Vec<u8>) {
    b.resize(b.len().next_multiple_of(64), 0);
}

/// Wraps a program in an install package, as real ones are laid out. With a key, it's as a package
/// is after a tool has taken its encryption off and changed nothing else: the table of contents
/// still marks the program encrypted, and the ticket still has a title key. That field here is
/// whatever the caller gives, which is random bytes: it's a key to nothing.
pub fn build_cia(program: &[u8], program_id: u64, marked_with: Option<[u8; 16]>) -> Vec<u8> {
    let mut head = vec![0u8; HEAD_LEN];
    put32(&mut head, 0, HEAD_LEN as u32);
    put32(&mut head, 8, CERT_LEN as u32);
    put32(&mut head, 12, TIK_LEN as u32);
    put32(&mut head, 16, TMD_LEN as u32);
    put32(&mut head, 20, META_LEN as u32);
    put64(&mut head, 24, program.len() as u64);
    head[0x20] = 0x80; // content 0 is here

    let mut tik = vec![0u8; TIK_LEN];
    tik[..4].copy_from_slice(&RSA_SIG.to_be_bytes());
    tik[SIG_SKIP..SIG_SKIP + 26].copy_from_slice(b"Root-CA00000003-XS0000000c");
    if let Some(k) = marked_with {
        tik[SIG_SKIP + 0x7F..SIG_SKIP + 0x8F].copy_from_slice(&k);
    }
    tik[SIG_SKIP + 0x9C..SIG_SKIP + 0xA4].copy_from_slice(&program_id.to_be_bytes());

    let mut tmd = vec![0u8; TMD_LEN];
    tmd[..4].copy_from_slice(&RSA_SIG.to_be_bytes());
    tmd[SIG_SKIP..SIG_SKIP + 26].copy_from_slice(b"Root-CA00000003-CP0000000b");
    tmd[SIG_SKIP + 0x4C..SIG_SKIP + 0x54].copy_from_slice(&program_id.to_be_bytes());
    tmd[SIG_SKIP + 0x9E..SIG_SKIP + 0xA0].copy_from_slice(&1u16.to_be_bytes()); // one content
    let rec = SIG_SKIP + 0xC4 + 64 * 0x24;
    // The content's id and index are 0.
    if marked_with.is_some() {
        tmd[rec + 6..rec + 8].copy_from_slice(&1u16.to_be_bytes());
    }
    tmd[rec + 8..rec + 16].copy_from_slice(&(program.len() as u64).to_be_bytes());
    tmd[rec + 16..rec + 48].copy_from_slice(&Sha256::digest(program));

    let mut meta = vec![0u8; META_LEN];
    let smdh = 0x400;
    meta[smdh..smdh + 4].copy_from_slice(b"SMDH");
    let name: Vec<u16> = "WittyPlay 3DS test".encode_utf16().collect();
    for lang in 0..16 {
        for (i, c) in name.iter().enumerate() {
            put16(&mut meta, smdh + 8 + lang * 0x200 + i * 2, *c);
            put16(&mut meta, smdh + 8 + lang * 0x200 + 0x80 + i * 2, *c);
        }
    }

    let mut out = head;
    pad64(&mut out);
    out.extend_from_slice(&[0u8; CERT_LEN]);
    pad64(&mut out);
    out.extend_from_slice(&tik);
    pad64(&mut out);
    out.extend_from_slice(&tmd);
    pad64(&mut out);
    out.extend_from_slice(program);
    pad64(&mut out);
    out.extend_from_slice(&meta);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use wittyplay_core::threeds::inspect_3ds;

    fn write(dir: &tempfile::TempDir, name: &str, b: &[u8]) -> std::path::PathBuf {
        let p = dir.path().join(name);
        std::fs::write(&p, b).unwrap();
        p
    }

    fn be16(b: &[u8], at: usize) -> u16 {
        u16::from_be_bytes(b[at..at + 2].try_into().unwrap())
    }

    #[test]
    fn the_program_is_the_instructions_then_the_constants_they_load() {
        let t = test_program();
        let words: Vec<u32> = t.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(words[0], 0xE3A0_7000, "mov r7,#0");
        assert_eq!(words[1], 0xE287_7001, "add r7,r7,#1");
        assert_eq!(words[2], 0xE207_A0FF, "and r10,r7,#0xFF");
        // The constants come after the last instruction, which is the branch back to the frame.
        let n_code = words.len() - 3;
        assert_eq!(&words[n_code..], &[TOP_SCREEN, SCREEN_BYTES, 16_666_667]);
    }

    #[test]
    fn every_load_finds_its_constant_and_every_branch_its_label() {
        let words: Vec<u32> = test_program().chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        for (i, &w) in words.iter().enumerate() {
            if w & 0xFFFF_0000 == 0xE59F_0000 {
                let at = i + 2 + (w & 0xFFF) as usize / 4;
                // Which register: 8 gets the screen, 9 the byte count, 0 the frame time.
                let want = match (w >> 12) & 0xF {
                    8 => TOP_SCREEN,
                    9 => SCREEN_BYTES,
                    0 => 16_666_667,
                    r => panic!("unexpected register {r}"),
                };
                assert_eq!(words[at], want);
            }
        }
        // The loop's branch is "not equal" and goes back to the byte store; the last is "always"
        // and goes back to the add that starts the frame.
        let branches: Vec<(usize, u32)> = words
            .iter()
            .enumerate()
            .take(words.len() - 3)
            .filter(|(_, w)| **w & 0x0F00_0000 == 0x0A00_0000)
            .map(|(i, w)| (i, *w))
            .collect();
        assert_eq!(branches.len(), 2);
        let land = |(i, w): (usize, u32)| (i as i64 + 2 + i64::from(((w & 0xFF_FFFF) << 8) as i32 >> 8)) as usize;
        assert_eq!(branches[0].1 >> 28, 1);
        assert_eq!(words[land(branches[0])] & 0xFFF0_0000, 0xE4C0_0000, "strb");
        assert_eq!(branches[1].1 >> 28, 14);
        assert_eq!(words[land(branches[1])], 0xE287_7001, "add r7,r7,#1");
    }

    #[test]
    fn the_program_fits_the_page_it_is_given() {
        assert!(test_program().len() < PAGE_SIZE);
    }

    #[test]
    fn the_ncch_has_its_magic_its_id_and_a_header_that_says_no_encryption() {
        let n = build_ncch(TEST_PROGRAM_ID);
        assert_eq!(&n[0x100..0x104], b"NCCH");
        assert_eq!(n.len() % 0x200, 0);
        assert_eq!(u32::from_le_bytes(n[0x104..0x108].try_into().unwrap()) as usize * 0x200, n.len());
        assert_eq!(u64::from_le_bytes(n[0x108..0x110].try_into().unwrap()), TEST_PROGRAM_ID);
        assert_eq!(n[0x188 + 7] & 0x04, 0x04, "NoCrypto");
        assert_eq!(n[0x188 + 7] & 0x21, 0, "no fixed key and no seed");
        // The exefs starts where the header says and its code matches its hash.
        let exefs = u32::from_le_bytes(n[0x1A0..0x1A4].try_into().unwrap()) as usize * 0x200;
        assert_eq!(&n[exefs..exefs + 5], b".code");
        let len = u32::from_le_bytes(n[exefs + 12..exefs + 16].try_into().unwrap()) as usize;
        let code = &n[exefs + 0x200..exefs + 0x200 + len];
        assert_eq!(&n[exefs + 0x1E0..exefs + 0x200], Sha256::digest(code).as_slice());
        assert_eq!(&code[..test_program().len()], test_program().as_slice());
        // The access descriptor repeats what the extended header grants.
        let ex = 0x200;
        assert_eq!(n[ex + 0x200..ex + 0x400], n[ex + 0x600..ex + 0x800]);
    }

    #[test]
    fn a_plain_package_reads_as_not_encrypted_and_its_program_copies_out() {
        let dir = tempfile::tempdir().unwrap();
        let ncch = build_ncch(TEST_PROGRAM_ID);
        let cia = write(&dir, "t.cia", &build_cia(&ncch, TEST_PROGRAM_ID, None));
        let info = inspect_3ds(&cia).unwrap();
        assert!(!info.encrypted);
        assert!(info.package);
        assert_eq!(info.program_len as usize, ncch.len());
        let out = dir.path().join("t.cxi");
        info.copy_program(&cia, &out).unwrap();
        let got = std::fs::read(&out).unwrap();
        assert_eq!(&got[0x100..0x104], b"NCCH");
        assert_eq!(got.len(), ncch.len());
        assert!(!inspect_3ds(&out).unwrap().package);
    }

    #[test]
    fn a_package_that_kept_its_ticket_still_reads_as_plain_because_its_bytes_say_so() {
        let dir = tempfile::tempdir().unwrap();
        let ncch = build_ncch(TEST_PROGRAM_ID);
        let key = [0xAB; 16];
        let bytes = build_cia(&ncch, TEST_PROGRAM_ID, Some(key));
        let cia = write(&dir, "m.cia", &bytes);
        assert!(!inspect_3ds(&cia).unwrap().encrypted);
        // And the two marks are there: the key field in the ticket, the flag in the table.
        let tik = (HEAD_LEN.next_multiple_of(64) + CERT_LEN).next_multiple_of(64);
        assert_eq!(&bytes[tik + SIG_SKIP + 0x7F..tik + SIG_SKIP + 0x8F], &key);
        let tmd = (tik + TIK_LEN).next_multiple_of(64);
        let rec = tmd + SIG_SKIP + 0xC4 + 64 * 0x24;
        assert_eq!(be16(&bytes, rec + 6) & 1, 1);
        let plain = build_cia(&ncch, TEST_PROGRAM_ID, None);
        assert_eq!(be16(&plain, rec + 6), 0);
        assert_eq!(&plain[tik + SIG_SKIP + 0x7F..tik + SIG_SKIP + 0x8F], &[0u8; 16]);
        assert_eq!(plain.len(), bytes.len());
    }

    #[test]
    fn the_package_is_laid_out_as_its_header_says() {
        let ncch = build_ncch(TEST_PROGRAM_ID);
        let b = build_cia(&ncch, TEST_PROGRAM_ID, None);
        let tik = (HEAD_LEN.next_multiple_of(64) + CERT_LEN).next_multiple_of(64);
        let tmd = (tik + TIK_LEN).next_multiple_of(64);
        let contents = (tmd + TMD_LEN).next_multiple_of(64);
        assert_eq!(&b[contents + 0x100..contents + 0x104], b"NCCH");
        let rec = tmd + SIG_SKIP + 0xC4 + 64 * 0x24;
        assert_eq!(&b[rec + 16..rec + 48], Sha256::digest(&ncch).as_slice(), "the table's checksum covers the program");
        assert_eq!(b.len(), (contents + ncch.len()).next_multiple_of(64) + META_LEN);
        assert_eq!(&b[b.len() - META_LEN + 0x400..b.len() - META_LEN + 0x404], b"SMDH");
    }

    #[test]
    fn the_gameid_sniffer_calls_it_a_plain_3ds_package() {
        let ncch = build_ncch(TEST_PROGRAM_ID);
        for key in [None, Some([7u8; 16])] {
            let f = wittyplay_gameid::sniff_bytes(&build_cia(&ncch, TEST_PROGRAM_ID, key));
            assert_eq!(f.console, "3ds");
            assert!(!f.encrypted);
        }
    }

    #[test]
    fn the_command_writes_a_package_and_needs_a_name_to_do_it() {
        assert_eq!(testcia(&[]).unwrap_err(), "-o is needed");
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.cia").to_string_lossy().into_owned();
        testcia(&["-o".into(), f.clone()]).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), build_cia(&build_ncch(TEST_PROGRAM_ID), TEST_PROGRAM_ID, None));
        testcia(&["-still-marked".into(), "-o".into(), f.clone()]).unwrap();
        let marked = std::fs::read(&f).unwrap();
        let tik = (HEAD_LEN.next_multiple_of(64) + CERT_LEN).next_multiple_of(64);
        assert_ne!(&marked[tik + SIG_SKIP + 0x7F..tik + SIG_SKIP + 0x8F], &[0u8; 16], "the key field is filled in");
        assert!(!inspect_3ds(&f).unwrap().encrypted);
    }
}
