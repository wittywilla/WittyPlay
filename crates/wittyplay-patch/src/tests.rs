use super::*;

fn ips(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"PATCH".to_vec();
    for r in records {
        out.extend_from_slice(r);
    }
    out.extend_from_slice(b"EOF");
    out
}

fn rec(off: usize, data: &[u8]) -> Vec<u8> {
    let mut v = vec![(off >> 16) as u8, (off >> 8) as u8, off as u8, (data.len() >> 8) as u8, data.len() as u8];
    v.extend_from_slice(data);
    v
}

fn num(mut b: Vec<u8>, mut v: u64) -> Vec<u8> {
    loop {
        let x = v & 0x7f;
        v >>= 7;
        if v == 0 {
            b.push(0x80 | x as u8);
            return b;
        }
        b.push(x as u8);
        v -= 1;
    }
}

/// Builds a patch from actions, the same way a tool making one would.
fn bps(source: &[u8], target: &[u8], actions: &[u8]) -> Vec<u8> {
    let mut out = b"BPS1".to_vec();
    out = num(out, source.len() as u64);
    out = num(out, target.len() as u64);
    out = num(out, 0);
    out.extend_from_slice(actions);
    out.extend_from_slice(&crc32fast::hash(source).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(target).to_le_bytes());
    let sum = crc32fast::hash(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

fn action(kind: u64, length: u64) -> Vec<u8> {
    num(Vec::new(), (length - 1) << 2 | kind)
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[test]
fn ips_writes_and_repeats() {
    let game = b"0123456789".to_vec();
    let run = [0, 0, 8, 0, 0, 0, 4, b'z'];
    let out = apply(&game, &ips(&[rec(2, b"ab"), run.to_vec()])).unwrap();
    assert_eq!(out, b"01ab4567zzzz");
    assert_eq!(game, b"0123456789");
}

#[test]
fn ips_can_cut() {
    let mut p = ips(&[rec(0, b"x")]);
    p.extend_from_slice(&[0, 0, 3]);
    assert_eq!(apply(b"0123456789", &p).unwrap(), b"x12");
}

#[test]
fn ips_that_keeps_writing_is_refused() {
    let run = [0, 0, 0, 0, 0, 0xff, 0xff, b'z'];
    let p = ips(&[run.repeat(MAX_IPS_WORK / 0xffff + 1)]);
    assert!(detect(&p).is_err(), "Detect accepted it");
    assert!(apply(b"0123456789", &p).is_err(), "Apply accepted it");
}

#[test]
fn ips_refuses_damage() {
    let good = ips(&[rec(2, b"ab")]);
    let mut junk = good.clone();
    junk.extend_from_slice(&[1, 2]);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("cut in a record", good[..good.len() - 5].to_vec()),
        ("no end", good[..good.len() - 3].to_vec()),
        ("junk after", junk),
        ("empty run", ips(&[vec![0, 0, 1, 0, 0, 0, 0, b'z']])),
        ("just the magic", b"PATCH".to_vec()),
    ];
    for (name, p) in cases {
        assert!(detect(&p).is_err(), "{name}: accepted");
    }
}

#[test]
fn bps_all_actions() {
    let source = b"HELLO WORLD";
    let target = b"HELLO THERE THERE";
    let a = cat(&[&action(0, 6), &action(1, 6), b"THERE ", &action(3, 5), &[0x80 | (6 << 1)]]);
    let out = apply(source, &bps(source, target, &a)).unwrap();
    assert_eq!(out, target);
}

#[test]
fn bps_copies_from_elsewhere_in_the_source() {
    let source = b"abcdef";
    let target = b"defabc";
    let a = cat(&[&action(2, 3), &[0x80 | (3 << 1)], &action(2, 3), &[0x80 | (6 << 1) | 1]]);
    assert_eq!(apply(source, &bps(source, target, &a)).unwrap(), target);
}

#[test]
fn bps_knows_the_wrong_game() {
    let p = bps(b"ABCD", b"ABCD", &action(0, 4));
    assert_eq!(apply(b"WXYZ", &p), Err(ERR_SOURCE));
    assert_eq!(apply(b"ABC", &p), Err(ERR_SOURCE));
}

#[test]
fn bps_checks_its_own_work() {
    let source = b"ABCD";
    let mut p = bps(source, b"ABCD", &action(0, 4));
    p[8] ^= 1;
    assert!(detect(&p).is_err(), "damage wasn't noticed");
    let bad = bps(source, b"ABCE", &action(0, 4));
    assert!(apply(source, &bad).is_err(), "wrong output wasn't noticed");
}

#[test]
fn bps_hostile_actions() {
    let source = [0u8; 16];
    let target = [0u8; 16];
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("reads past the patch", cat(&[&action(1, 16), &[1, 2]])),
        ("writes past the end", action(1, 1000)),
        ("source read past end", cat(&[&action(0, 16), &action(0, 16)])),
        ("source copy before 0", cat(&[&action(2, 4), &[0x80 | (100 << 1) | 1]])),
        ("source copy past end", cat(&[&action(2, 4), &[0x80 | (100 << 1)]])),
        ("target copy from future", cat(&[&action(3, 4), &[0x80 | (1 << 1)]])),
        ("target copy before 0", cat(&[&action(3, 4), &[0x80 | (100 << 1) | 1]])),
        ("number never ends", vec![0x7f; 40]),
    ];
    for (name, a) in cases {
        assert!(apply(&source, &bps(&source, &target, &a)).is_err(), "{name}: accepted");
    }
}

#[test]
fn sizes_are_limited() {
    let mut huge = b"BPS1".to_vec();
    huge.push(0x80);
    huge.extend_from_slice(&[0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x80]);
    huge.push(0x80);
    huge.extend_from_slice(&crc32fast::hash(&[]).to_le_bytes());
    huge.extend_from_slice(&0u32.to_le_bytes());
    let sum = crc32fast::hash(&huge);
    huge.extend_from_slice(&sum.to_le_bytes());
    assert!(detect(&huge).is_err(), "a patch for an enormous game was accepted");
    assert!(detect(&vec![0u8; MAX_PATCH + 1]).is_err(), "an oversized patch was accepted");
    let p = ips(&[vec![0xff, 0xff, 0xfe, 0, 0, 0xff, 0xff, b'z']]);
    assert!(apply(&[], &p).is_ok(), "a large but legal run");
}

#[test]
fn other_files_are_refused() {
    for p in [&b""[..], b"hello", b"<svg></svg>", b"PATC"] {
        assert!(detect(p).is_err(), "{p:?} was accepted");
    }
}

/// A small deterministic generator so the test needs no engine and always runs the same.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn random_patches_never_panic() {
    let mut r = Rng(0x9e3779b97f4a7c15);
    let game = vec![0u8; 1024];
    for i in 0..20000 {
        let len = (r.next() % 200) as usize;
        let mut p: Vec<u8> = (0..len).map(|_| r.next() as u8).collect();
        let magic: &[u8] = if i % 2 == 0 { b"PATCH" } else { b"BPS1" };
        let k = magic.len().min(p.len());
        p[..k].copy_from_slice(&magic[..k]);
        if i % 2 == 1 && p.len() > 16 {
            let n = p.len();
            let sum = crc32fast::hash(&p[..n - 4]);
            p[n - 4..].copy_from_slice(&sum.to_le_bytes());
        }
        let _ = apply(&game, &p);
    }
}

#[test]
fn fuzz_apply_fixed_mutations() {
    let seeds = [ips(&[rec(2, b"a")]), bps(b"ABCD", b"ABCD", &action(0, 4))];
    for seed in &seeds {
        let mut cases = vec![seed.clone(), Vec::new()];
        for cut in 0..seed.len() {
            cases.push(seed[..cut].to_vec());
        }
        for pos in 0..seed.len() {
            for bit in [0x01u8, 0x80, 0xff] {
                let mut m = seed.clone();
                m[pos] ^= bit;
                cases.push(m);
            }
        }
        for p in cases {
            if let Ok(out) = apply(b"ABCDEFGH", &p) {
                assert!(out.len() <= MAX_OUTPUT, "too large");
            }
        }
    }
}
