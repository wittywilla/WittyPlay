// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Expands the `printf` format a core logs with, and answers the performance interface cores use
//! for timing and for picking their SIMD paths.
//!
//! A libretro core's log callback is variadic: `log(level, format, ...)`. Stable Rust can't define
//! a variadic function, so the callback is declared with the six words a caller would have put
//! after the format. That reads them correctly where a variadic call puts its integer arguments
//! where a plain call would (see [`can_read_varargs`]), and the format is shown as it is
//! elsewhere.

use crate::ffi::c_string_at;
use std::sync::OnceLock;
use std::time::Instant;

#[cfg(test)]
thread_local! {
    /// Lets a test act as a platform that can't read the arguments.
    pub(crate) static CAN_READ_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether a C variadic call's integer arguments arrive where a plain call's would. They do on
/// these platforms. On Apple's arm64 they are on the stack instead, and the 32-bit platforms split
/// wide ones, so the format is shown unexpanded there.
pub(crate) fn can_read_varargs() -> bool {
    #[cfg(test)]
    if let Some(v) = CAN_READ_OVERRIDE.with(std::cell::Cell::get) {
        return v;
    }
    cfg!(target_arch = "x86_64") || (cfg!(target_arch = "aarch64") && !cfg!(target_vendor = "apple"))
}

/// Windows passes a variadic double in the same place as an integer. Elsewhere it travels in a
/// register a callback can't see.
const FLOATS_IN_WORDS: bool = cfg!(windows);

/// What a conversion's flags, width and precision say.
#[derive(Default, Clone, Copy)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    prec: Option<usize>,
}

/// Pads `body` to the width. A number's zero padding goes after its sign and prefix.
fn pad(out: &mut Vec<u8>, sign_prefix: &[u8], body: &[u8], spec: &Spec, zero_ok: bool) {
    let len = sign_prefix.len() + body.len();
    let fill = spec.width.saturating_sub(len);
    if spec.left {
        out.extend_from_slice(sign_prefix);
        out.extend_from_slice(body);
        out.resize(out.len() + fill, b' ');
    } else if spec.zero && zero_ok {
        out.extend_from_slice(sign_prefix);
        out.resize(out.len() + fill, b'0');
        out.extend_from_slice(body);
    } else {
        out.resize(out.len() + fill, b' ');
        out.extend_from_slice(sign_prefix);
        out.extend_from_slice(body);
    }
}

fn fmt_signed(out: &mut Vec<u8>, v: i64, spec: &Spec) {
    let sign: &[u8] = if v < 0 {
        b"-"
    } else if spec.plus {
        b"+"
    } else if spec.space {
        b" "
    } else {
        b""
    };
    let mut digits = v.unsigned_abs().to_string().into_bytes();
    if let Some(p) = spec.prec {
        if p == 0 && v == 0 {
            digits.clear();
        }
        while digits.len() < p {
            digits.insert(0, b'0');
        }
    }
    pad(out, sign, &digits, spec, spec.prec.is_none());
}

fn fmt_unsigned(out: &mut Vec<u8>, v: u64, conv: u8, spec: &Spec) {
    let mut digits = match conv {
        b'x' => format!("{v:x}"),
        b'X' => format!("{v:X}"),
        b'o' => format!("{v:o}"),
        _ => v.to_string(),
    }
    .into_bytes();
    if let Some(p) = spec.prec {
        if p == 0 && v == 0 {
            digits.clear();
        }
        while digits.len() < p {
            digits.insert(0, b'0');
        }
    }
    let prefix: &[u8] = match (spec.alt, conv, v) {
        (true, b'x', v) if v != 0 => b"0x",
        (true, b'X', v) if v != 0 => b"0X",
        (true, b'o', _) if digits.first() != Some(&b'0') => b"0",
        _ => b"",
    };
    pad(out, prefix, &digits, spec, spec.prec.is_none());
}

fn fmt_text(out: &mut Vec<u8>, s: &[u8], spec: &Spec) {
    let s = match spec.prec {
        // A precision is a number of characters, not bytes.
        Some(p) => {
            let text = String::from_utf8_lossy(s);
            let cut: String = text.chars().take(p).collect();
            return pad(out, b"", cut.as_bytes(), &Spec { zero: false, ..*spec }, false);
        }
        None => s,
    };
    pad(out, b"", s, &Spec { zero: false, ..*spec }, false);
}

/// `%e` of a finite number: `d.dddde+XX`.
fn exp_form(v: f64, prec: usize, upper: bool) -> String {
    let s = format!("{v:.prec$e}");
    // Rust writes `1.5e2`; C writes `1.5e+02`.
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = exp.parse().unwrap_or(0);
    let sign = if e < 0 { '-' } else { '+' };
    let r = format!("{mant}e{sign}{:02}", e.abs());
    if upper { r.to_uppercase() } else { r }
}

fn fmt_float(out: &mut Vec<u8>, v: f64, conv: u8, spec: &Spec) {
    let upper = conv.is_ascii_uppercase();
    let sign: &[u8] = if v.is_sign_negative() && !v.is_nan() {
        b"-"
    } else if spec.plus {
        b"+"
    } else if spec.space {
        b" "
    } else {
        b""
    };
    let a = v.abs();
    if !a.is_finite() {
        let t = match (a.is_nan(), upper) {
            (true, false) => "nan",
            (true, true) => "NAN",
            (false, false) => "inf",
            (false, true) => "INF",
        };
        return pad(out, sign, t.as_bytes(), spec, false);
    }
    let prec = spec.prec.unwrap_or(6);
    let body = match conv.to_ascii_lowercase() {
        b'f' => {
            let mut s = format!("{a:.prec$}");
            if spec.alt && prec == 0 {
                s.push('.');
            }
            s
        }
        b'e' => exp_form(a, prec, upper),
        _ => {
            // %g: the shorter of %e and %f for this many significant digits.
            let p = if prec == 0 { 1 } else { prec };
            let x =
                if a == 0.0 { 0 } else { exp_form(a, p - 1, false).split_once('e').and_then(|(_, e)| e.parse::<i32>().ok()).unwrap_or(0) };
            let mut s = if x >= -4 && (x as i64) < p as i64 {
                format!("{a:.*}", (p as i64 - 1 - i64::from(x)).max(0) as usize)
            } else {
                exp_form(a, p - 1, false)
            };
            if !spec.alt {
                s = strip_zeros(&s);
            }
            if upper { s.to_uppercase() } else { s }
        }
    };
    pad(out, sign, body.as_bytes(), spec, true);
}

/// Takes trailing zeros (and a bare point) off the mantissa of a `%g` result.
fn strip_zeros(s: &str) -> String {
    let (mant, exp) = match s.split_once('e') {
        Some((m, e)) => (m, Some(e)),
        None => (s, None),
    };
    let mant = if mant.contains('.') { mant.trim_end_matches('0').trim_end_matches('.') } else { mant };
    match exp {
        Some(e) => format!("{mant}e{e}"),
        None => mant.to_string(),
    }
}

/// Expands a `printf` format from a core, because "failed to open %s" says little without the
/// name. `args` are the words that came after the format.
pub(crate) fn format_log(format: &str, args: [usize; 6]) -> String {
    if !can_read_varargs() || !format.contains('%') {
        return format.to_string();
    }
    let f = format.as_bytes();
    let mut b: Vec<u8> = Vec::with_capacity(format.len() + 32);
    let mut next = 0;
    let mut arg = || -> Option<usize> {
        let v = args.get(next).copied();
        if v.is_some() {
            next += 1;
        }
        v
    };
    let mut i = 0;
    while i < f.len() {
        if f[i] != b'%' {
            b.push(f[i]);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        let mut spec = Spec::default();
        while i < f.len() && b"-+ #0".contains(&f[i]) {
            match f[i] {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alt = true,
                _ => spec.zero = true,
            }
            i += 1;
        }
        // The width, then a precision after a point; each a number or `*`, an argument.
        let mut in_prec = false;
        let mut have_prec_digits = false;
        while i < f.len() && (f[i].is_ascii_digit() || f[i] == b'.' || f[i] == b'*') {
            match f[i] {
                b'*' => {
                    let Some(v) = arg() else {
                        b.extend_from_slice(&f[start..]);
                        return String::from_utf8_lossy(&b).into_owned();
                    };
                    let n = v as u32 as i32;
                    if in_prec {
                        spec.prec = usize::try_from(n).ok();
                        have_prec_digits = true;
                    } else {
                        if n < 0 {
                            spec.left = true;
                        }
                        spec.width = n.unsigned_abs() as usize;
                    }
                }
                b'.' => {
                    in_prec = true;
                    spec.prec = Some(0);
                }
                d => {
                    let d = usize::from(d - b'0');
                    if in_prec {
                        let cur = if have_prec_digits { spec.prec.unwrap_or(0) } else { 0 };
                        spec.prec = Some(cur.saturating_mul(10).saturating_add(d));
                        have_prec_digits = true;
                    } else {
                        spec.width = spec.width.saturating_mul(10).saturating_add(d);
                    }
                }
            }
            i += 1;
        }
        let mut long = false;
        while i < f.len() && b"hlLzjtqI".contains(&f[i]) {
            if f[i] != b'h' {
                long = true;
            }
            i += 1;
        }
        if i >= f.len() {
            b.extend_from_slice(&f[start..]);
            break;
        }
        let conv = f[i];
        if conv == b'%' {
            b.push(b'%');
            i += 1;
            continue;
        }
        if b"fFeEgGaA".contains(&conv) {
            if !FLOATS_IN_WORDS {
                b.push(b'?');
                i += 1;
                continue;
            }
            match arg() {
                Some(v) if !matches!(conv, b'a' | b'A') => fmt_float(&mut b, f64::from_bits(v as u64), conv, &spec),
                _ => b.push(b'?'),
            }
            i += 1;
            continue;
        }
        let Some(v) = arg() else {
            b.extend_from_slice(&f[start..=i]);
            i += 1;
            continue;
        };
        match conv {
            b's' => {
                if v < 4096 {
                    b.extend_from_slice(b"(null)");
                } else {
                    // SAFETY: the core passed this as a `%s` argument, which promises a C string.
                    let s = unsafe { c_string_at(v) };
                    fmt_text(&mut b, s.as_bytes(), &spec);
                }
            }
            b'd' | b'i' => {
                let n = if long { v as u64 as i64 } else { i64::from(v as u32 as i32) };
                fmt_signed(&mut b, n, &spec);
            }
            b'u' | b'x' | b'X' | b'o' => {
                let n = if long { v as u64 } else { u64::from(v as u32) };
                fmt_unsigned(&mut b, n, conv, &spec);
            }
            b'c' => {
                let mut tmp = [0u8; 4];
                let s = char::from(v as u8).encode_utf8(&mut tmp);
                fmt_text(&mut b, s.as_bytes(), &Spec { prec: None, ..spec });
            }
            b'p' => b.extend_from_slice(format!("{v:#x}").as_bytes()),
            _ => b.extend_from_slice(&f[start..=i]),
        }
        i += 1;
    }
    String::from_utf8_lossy(&b).into_owned()
}

// ---- retro_perf_callback: cores use it for timing and to pick their SIMD paths ----

fn perf_start() -> &'static Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now)
}

/// `get_time_usec`.
pub(crate) extern "C" fn perf_time_usec() -> i64 {
    i64::try_from(perf_start().elapsed().as_micros()).unwrap_or(i64::MAX)
}

/// `get_perf_counter`.
pub(crate) extern "C" fn perf_counter() -> u64 {
    u64::try_from(perf_start().elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// `perf_register`, `perf_start`, `perf_stop` and `perf_log`: some cores call these without
/// checking the answer, so they all work, and do nothing.
pub(crate) extern "C" fn perf_nothing(_counter: *mut std::ffi::c_void) {}

/// `get_cpu_features`: libretro's `RETRO_SIMD_*` bits.
pub(crate) extern "C" fn perf_cpu_features() -> u64 {
    let mut f = 0u64;
    let mut set = |have: bool, bit: u32| {
        if have {
            f |= 1 << bit;
        }
    };
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        let sse2 = std::arch::is_x86_feature_detected!("sse2");
        set(sse2, 0); // anything with SSE2 has SSE
        set(sse2, 1);
        set(std::arch::is_x86_feature_detected!("avx"), 4);
        set(std::arch::is_x86_feature_detected!("sse3"), 6);
        set(std::arch::is_x86_feature_detected!("ssse3"), 7);
        set(std::arch::is_x86_feature_detected!("sse4.1"), 10);
        set(std::arch::is_x86_feature_detected!("sse4.2"), 11);
        set(std::arch::is_x86_feature_detected!("avx2"), 12);
    }
    #[cfg(target_arch = "aarch64")]
    set(std::arch::is_aarch64_feature_detected!("neon"), 5);
    #[cfg(target_arch = "arm")]
    set(cfg!(target_feature = "neon"), 5);
    let _ = &mut set;
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes the formatter read arguments, for as long as it lives.
    struct ForceReadable;
    impl ForceReadable {
        fn new() -> ForceReadable {
            CAN_READ_OVERRIDE.with(|c| c.set(Some(true)));
            ForceReadable
        }
    }
    impl Drop for ForceReadable {
        fn drop(&mut self) {
            CAN_READ_OVERRIDE.with(|c| c.set(None));
        }
    }

    #[test]
    fn core_logs_keep_their_arguments() {
        // The formatter is the same everywhere; where a platform can't read the arguments, the test
        // still checks the formatting as if it could.
        let _can = ForceReadable::new();
        let name = std::ffi::CString::new("disksys.rom").unwrap();
        let n = name.as_ptr() as usize;
        let cases: [(&str, [usize; 6], &str); 10] = [
            ("plain", [0; 6], "plain"),
            ("100%%", [0; 6], "100%"),
            ("missing %s", [n, 0, 0, 0, 0, 0], "missing disksys.rom"),
            ("%d of %u at %#x", [u32::MAX as usize, 7, 255, 0, 0, 0], "-1 of 7 at 0xff"),
            ("%5d|%-3d|%03d", [1, 2, 3, 0, 0, 0], "    1|2  |003"),
            // A value only a 64-bit platform can hold.
            ("%lu %zu", [(1u64 << 40) as usize, 5, 0, 0, 0, 0], if usize::BITS == 64 { "1099511627776 5" } else { "0 5" }),
            ("%c", ['x' as usize, 0, 0, 0, 0, 0], "x"),
            ("%s", [0; 6], "(null)"),
            ("%d %d %d %d %d %d %d", [1, 2, 3, 4, 5, 6], "1 2 3 4 5 6 %d"),
            ("ends %", [0; 6], "ends %"),
        ];
        for (format, args, want) in cases {
            assert_eq!(format_log(format, args), want, "{format:?}");
        }
    }

    #[test]
    fn precision_width_and_floats() {
        let _can = ForceReadable::new();
        assert_eq!(format_log("%.3s|%5.2s|", [c_ptr(b"abcdef\0"), c_ptr(b"xyz\0"), 0, 0, 0, 0]), "abc|   xy|");
        assert_eq!(format_log("%*d|%-*d|", [4, 7, 3, 8, 0, 0]), "   7|8  |");
        assert_eq!(format_log("%.3d|%+d|% d", [5, 5, 5, 0, 0, 0]), "005|+5| 5");
        assert_eq!(format_log("%x %X %o %#o", [255, 255, 8, 8, 0, 0]), "ff FF 10 010");
        let mut b = Vec::new();
        fmt_float(&mut b, 1.5, b'f', &Spec { prec: Some(2), ..Spec::default() });
        assert_eq!(b, b"1.50");
        b.clear();
        fmt_float(&mut b, 150.0, b'e', &Spec::default());
        assert_eq!(b, b"1.500000e+02");
        b.clear();
        fmt_float(&mut b, 0.0001234, b'g', &Spec::default());
        assert_eq!(b, b"0.0001234");
        b.clear();
        fmt_float(&mut b, 1234567.0, b'g', &Spec::default());
        assert_eq!(b, b"1.23457e+06");
    }

    fn c_ptr(b: &'static [u8]) -> usize {
        b.as_ptr() as usize
    }

    #[test]
    fn a_platform_that_cannot_read_arguments_shows_the_format() {
        CAN_READ_OVERRIDE.with(|c| c.set(Some(false)));
        let got = format_log("Could not load %s", [1, 2, 3, 4, 5, 6]);
        CAN_READ_OVERRIDE.with(|c| c.set(None));
        assert_eq!(got, "Could not load %s");
    }

    #[test]
    fn perf_clock_advances() {
        let a = perf_time_usec();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(perf_time_usec() > a);
        assert!(perf_counter() > 0);
        perf_nothing(std::ptr::null_mut());
        let _ = perf_cpu_features();
    }
}
