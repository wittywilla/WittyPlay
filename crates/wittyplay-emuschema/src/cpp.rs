// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Just enough C++ reading to pull settings out of an emulator's source: comments stripped, the
//! branches of `#if` that a Linux x86-64 build takes, enums and their values, constants, and the
//! arithmetic a default is sometimes written as. Nothing here runs the source; it only reads it.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::{Captures, Regex};

/// Compiles a fixed pattern.
pub(crate) fn re(p: &str) -> Regex {
    Regex::new(p).expect("a fixed pattern")
}

/// Removes `//` and `/* */` comments, leaving strings alone.
pub(crate) fn strip_comments(src: &str) -> String {
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'"' || c == b'\'' {
            let mut j = i + 1;
            while j < b.len() && b[j] != c && b[j] != b'\n' {
                if b[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            if j >= b.len() {
                j = b.len() - 1;
            }
            out.extend_from_slice(&b[i..=j]);
            i = j;
        } else if c == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            if i < b.len() {
                out.push(b'\n');
            }
        } else if c == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            let rest = &b[i + 2..];
            let Some(end) = rest.windows(2).position(|w| w == b"*/") else {
                return String::from_utf8_lossy(&out).into_owned();
            };
            // Keep the line count, for anyone reading an error against the source.
            let skipped = &b[i..i + 2 + end + 2];
            out.extend(std::iter::repeat_n(b'\n', skipped.iter().filter(|&&x| x == b'\n').count()));
            i += 2 + end + 1;
        } else {
            out.push(c);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Macros a Linux x86-64 build defines.
static DEFINED: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "__linux__",
        "__unix__",
        "_M_X86_64",
        "_M_X86",
        "__x86_64__",
        "_M_SSE",
        "HAS_LIBMGBA",
        "USE_VULKAN",
        "ENABLE_VULKAN",
        "ENABLE_OPENGL",
        "HAVE_VULKAN",
        "HAVE_OPENGL",
        "__unix",
        "linux",
        "USE_DISCORD_PRESENCE",
        "HAVE_X11",
        "USE_OPENGL",
        "JIT_ENABLED",
        "BOOST_OS_UNIX",
        "BOOST_OS_LINUX",
    ]
    .into_iter()
    .collect()
});

/// Macros a Linux x86-64 build doesn't define. Anything in neither list in an `#if` is taken to
/// be true: most such tests are features a full build has.
static UNDEFINED: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "ANDROID",
        "__ANDROID__",
        "_WIN32",
        "_WIN64",
        "WIN32",
        "_MSC_VER",
        "__APPLE__",
        "__APPLE_CC__",
        "IOS",
        "__IOS__",
        "TARGET_OS_IOS",
        "_M_ARM_64",
        "_M_ARM64",
        "__aarch64__",
        "__arm__",
        "_M_ARM",
        "__FreeBSD__",
        "__OpenBSD__",
        "__NetBSD__",
        "__HAIKU__",
        "__SWITCH__",
        "__LIBRETRO__",
        "LIBRETRO",
        "_DEBUG",
        "TARGET_UWP",
        "PPSSPP_PLATFORM_UWP",
        "MOBILE_DEVICE",
        "__EMSCRIPTEN__",
        "GOLD",
        "TARGET_IPHONE",
        "TARGET_NO_NIXPROF",
        "__vita__",
        "__PS3__",
        "__ORBIS__",
        "__wasm__",
        "WINAPI_FAMILY",
        "PCSX2_DEVBUILD",
        "PCSX2_DEBUG",
        "USE_DX11",
        "BOOST_OS_WINDOWS",
        "BOOST_OS_MACOS",
        "USE_DX9",
        "VIDEO_ROUTING",
        "USE_OMX",
        // yuzu's family: NCE runs only on an ARM64 host; Solaris and Managarm are other systems.
        "HAS_NCE",
        "__sun__",
        "__managarm__",
    ]
    .into_iter()
    .collect()
});

/// Macros with a value on a Linux x86-64 build.
fn macro_value(name: &str) -> Option<&'static str> {
    match name {
        "HOST_CPU" => Some("CPU_X64"),
        "HOST_OS" => Some("OS_LINUX"),
        _ => None,
    }
}

static COMPARE: LazyLock<Regex> = LazyLock::new(|| re(r"(\w+)\s*(==|!=)\s*(\w+)"));
static DEFINED_CALL: LazyLock<Regex> = LazyLock::new(|| re(r"defined\s*\(?\s*(\w+)\s*\)?"));
static PLATFORM: LazyLock<Regex> = LazyLock::new(|| re(r"PPSSPP_PLATFORM\s*\(\s*(\w+)\s*\)|PPSSPP_ARCH\s*\(\s*(\w+)\s*\)"));
static BARE_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z_]\w*"));

/// What a macro name is worth in an `#if` on a Linux x86-64 build: "1" or "0".
fn macro_truth(name: &str) -> &'static str {
    if DEFINED.contains(name) {
        "1"
    } else if UNDEFINED.contains(name) {
        "0"
    } else {
        "1"
    }
}

/// Evaluates the condition of an `#if` well enough: `defined(X)` of the macros above, the
/// `PPSSPP_PLATFORM()` and `PPSSPP_ARCH()` tests, `!`, `&&` and `||`. What it can't read counts as
/// true.
pub(crate) fn cond(c: &str) -> bool {
    let c = c.trim();
    // Comparisons of macros with values: HOST_CPU == CPU_ARM.
    let c = COMPARE.replace_all(c, |m: &Captures| {
        let a: &str = macro_value(&m[1]).map_or(&m[1], |v| v);
        let b: &str = macro_value(&m[3]).map_or(&m[3], |v| v);
        if (a == b) == (&m[2] == "==") { "1" } else { "0" }
    });
    let c = PLATFORM.replace_all(&c, |m: &Captures| {
        let name = format!("{}{}", m.get(1).map_or("", |x| x.as_str()), m.get(2).map_or("", |x| x.as_str()));
        match name.as_str() {
            "LINUX" | "UNIX" | "AMD64" | "X86" | "64BIT" => "1",
            _ => "0",
        }
    });
    let c = DEFINED_CALL.replace_all(&c, |m: &Captures| macro_truth(&m[1]));
    // Bare macro names: the platform ones are 0 or 1, others true.
    let c = BARE_NAME.replace_all(&c, |m: &Captures| macro_truth(&m[0]));
    eval_bool(&c)
}

/// Evaluates 0/1 with `!`, `&&`, `||` and brackets.
fn eval_bool(s: &str) -> bool {
    let mut p = BoolParser { s: s.replace(' ', "").into_bytes(), i: 0 };
    p.or()
}

struct BoolParser {
    s: Vec<u8>,
    i: usize,
}

impl BoolParser {
    fn at(&self, pat: &[u8]) -> bool {
        self.s[self.i..].starts_with(pat)
    }

    fn or(&mut self) -> bool {
        let mut v = self.and();
        while self.at(b"||") {
            self.i += 2;
            let w = self.and();
            v = v || w;
        }
        v
    }

    fn and(&mut self) -> bool {
        let mut v = self.unary();
        while self.at(b"&&") {
            self.i += 2;
            let w = self.unary();
            v = v && w;
        }
        v
    }

    fn unary(&mut self) -> bool {
        if self.i < self.s.len() && self.s[self.i] == b'!' {
            self.i += 1;
            return !self.unary();
        }
        if self.i < self.s.len() && self.s[self.i] == b'(' {
            self.i += 1;
            let v = self.or();
            if self.i < self.s.len() && self.s[self.i] == b')' {
                self.i += 1;
            }
            return v;
        }
        let start = self.i;
        while self.i < self.s.len() && !b"&|()!".contains(&self.s[self.i]) {
            self.i += 1;
        }
        // A comparison or anything else unreadable is taken as true.
        &self.s[start..self.i] != b"0"
    }
}

/// One frame of the `#if` stack.
struct Frame {
    parent: bool,
    taken: bool,
}

/// Strips comments and keeps only the lines a Linux x86-64 build compiles.
pub(crate) fn preprocess(src: &str) -> String {
    let src = strip_comments(src);
    let mut stack: Vec<Frame> = Vec::new();
    let mut active = true;
    let mut out: Vec<&str> = Vec::new();
    for l in src.split('\n') {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix('#') {
            let d = rest.trim();
            if let Some(r) = d.strip_prefix("ifdef") {
                let c = cond(&format!("defined({})", r.trim()));
                stack.push(Frame { parent: active, taken: c });
                active = active && c;
                out.push("");
                continue;
            }
            if let Some(r) = d.strip_prefix("ifndef") {
                // An include guard, mostly: only a macro this knows a Linux build defines is
                // taken as defined here.
                let c = !DEFINED.contains(r.trim());
                stack.push(Frame { parent: active, taken: c });
                active = active && c;
                out.push("");
                continue;
            }
            if let Some(r) = d.strip_prefix("if") {
                let c = cond(r);
                stack.push(Frame { parent: active, taken: c });
                active = active && c;
                out.push("");
                continue;
            }
            if let Some(r) = d.strip_prefix("elif") {
                if let Some(f) = stack.last_mut() {
                    let c = !f.taken && cond(r);
                    f.taken = f.taken || c;
                    active = f.parent && c;
                }
                out.push("");
                continue;
            }
            if d.starts_with("else") {
                if let Some(f) = stack.last_mut() {
                    active = f.parent && !f.taken;
                    f.taken = true;
                }
                out.push("");
                continue;
            }
            if d.starts_with("endif") {
                if let Some(f) = stack.pop() {
                    active = f.parent;
                }
                out.push("");
                continue;
            }
        }
        out.push(if active { l } else { "" });
    }
    out.join("\n")
}

/// One value of a C++ enum.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Enumerator {
    pub(crate) name: String,
    pub(crate) value: i64,
}

static ENUM_DECL: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)\benum\s+(?:class\s+|struct\s+)?(\w*)\s*(?::\s*[\w:\s]+?)?\s*\{(.*?)\}"));
static WORD: LazyLock<Regex> = LazyLock::new(|| re(r"^\w+$"));

/// Finds every enum in `src`: by name, its values in order.
pub(crate) fn parse_enums(src: &str, consts: &HashMap<String, String>) -> HashMap<String, Vec<Enumerator>> {
    let mut out: HashMap<String, Vec<Enumerator>> = HashMap::new();
    for (i, m) in ENUM_DECL.captures_iter(src).enumerate() {
        let mut name = m[1].to_string();
        let body = &m[2];
        if name.is_empty() {
            name = format!("(anonymous {i})"); // kept apart, for their names' values
        }
        let mut list = Vec::new();
        let mut next = 0i64;
        let mut local = consts.clone();
        for item in split_top(body, b',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let (en, expr) = match item.split_once('=') {
                Some((en, expr)) => (en.trim(), Some(expr)),
                None => (item, None),
            };
            if !WORD.is_match(en) {
                continue;
            }
            if let Some(expr) = expr
                && let Some(v) = eval_num(expr, &local)
            {
                next = v as i64;
            }
            list.push(Enumerator { name: en.to_string(), value: next });
            local.insert(en.to_string(), next.to_string());
            local.insert(format!("{name}::{en}"), next.to_string());
            next += 1;
        }
        if out.get(&name).is_none_or(Vec::is_empty) {
            out.insert(name, list);
        }
    }
    out
}

/// Splits `s` at `sep` where it isn't inside brackets or a string.
pub(crate) fn split_top(s: &str, sep: u8) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut in_str = 0u8;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if in_str != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == in_str {
                in_str = 0;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' | b'\'' => {
                // A digit separator: 100'000.
                if c == b'\'' && i > 0 && b[i - 1].is_ascii_digit() {
                    i += 1;
                    continue;
                }
                in_str = c;
            }
            // Not < and >: "1 << 6" is more common in a default than a template.
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => depth -= 1,
            _ => {}
        }
        if c == sep && depth == 0 {
            out.push(&s[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    out.push(&s[start..]);
    out
}

static CONST_DECL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?m)^\s*(?:static\s+)?(?:inline\s+)?(?:constexpr|const)\s+(?:static\s+)?[\w:<>]+\s+(\w+)\s*=\s*([^;]+);"));
static DEFINE_DECL: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*#\s*define\s+(\w+)\s+(.+)$"));

/// Finds constants and simple `#define`s, adding them to `into`.
pub(crate) fn parse_consts(src: &str, into: &mut HashMap<String, String>) {
    for m in CONST_DECL.captures_iter(src) {
        into.insert(m[1].to_string(), m[2].trim().to_string());
    }
    for m in DEFINE_DECL.captures_iter(src) {
        into.insert(m[1].to_string(), m[2].trim().to_string());
    }
}

/// The constants and `#define`s of `src`.
pub(crate) fn consts_of(src: &str) -> HashMap<String, String> {
    let mut into = HashMap::new();
    parse_consts(src, &mut into);
    into
}

static CAST: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:static_cast|reinterpret_cast)\s*<[^>]*>|\(\s*(?:u8|u16|u32|u64|s8|s16|s32|s64|int|float|double|unsigned|uint32_t|int32_t|bool)\s*\)",
    )
});

/// Evaluates a numeric C++ expression: literals in any base, with suffixes, `true` and `false`,
/// named constants, casts, and `+ - * / % << >> | & ~`.
pub(crate) fn eval_num(expr: &str, consts: &HashMap<String, String>) -> Option<f64> {
    eval_num_depth(expr, consts, 0)
}

fn eval_num_depth(expr: &str, consts: &HashMap<String, String>, depth: usize) -> Option<f64> {
    if depth > 8 {
        return None;
    }
    let expr = CAST.replace_all(expr, "");
    let mut p = NumParser { s: expr.trim().to_string(), i: 0, consts, depth };
    let v = p.expr(0)?;
    p.space();
    if p.i != p.s.len() {
        return None;
    }
    Some(v)
}

struct NumParser<'a> {
    s: String,
    i: usize,
    consts: &'a HashMap<String, String>,
    depth: usize,
}

fn bin_prec(op: &str) -> Option<u8> {
    Some(match op {
        "|" => 1,
        "^" => 2,
        "&" => 3,
        "<<" | ">>" => 4,
        "+" | "-" => 5,
        "*" | "/" | "%" => 6,
        _ => return None,
    })
}

static NUM_LIT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^(0[xX][0-9a-fA-F']+|0[bB][01']+|[0-9][0-9']*\.?[0-9']*(?:[eE][-+]?[0-9]+)?|\.[0-9]+(?:[eE][-+]?[0-9]+)?)([uUlLfF]*)")
});
static IDENT: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z_]\w*(?:::[A-Za-z_]\w*)*"));

impl NumParser<'_> {
    fn space(&mut self) {
        let b = self.s.as_bytes();
        while self.i < b.len() && matches!(b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn op(&mut self) -> Option<&'static str> {
        self.space();
        let rest = &self.s[self.i..];
        if rest.starts_with("||") || rest.starts_with("&&") {
            return None;
        }
        ["<<", ">>", "|", "^", "&", "+", "-", "*", "/", "%"].into_iter().find(|o| rest.starts_with(*o))
    }

    fn expr(&mut self, min_prec: u8) -> Option<f64> {
        let mut l = self.unary()?;
        loop {
            let Some(o) = self.op() else {
                return Some(l);
            };
            let prec = bin_prec(o)?;
            if prec <= min_prec {
                return Some(l);
            }
            self.i += o.len();
            let r = self.expr(prec)?;
            l = match o {
                "+" => l + r,
                "-" => l - r,
                "*" => l * r,
                "/" => {
                    if r == 0.0 {
                        return None;
                    }
                    l / r
                }
                "%" => {
                    if r as i64 == 0 {
                        return None;
                    }
                    (l as i64).wrapping_rem(r as i64) as f64
                }
                "<<" => (l as i64).checked_shl(r as u32).unwrap_or(0) as f64,
                ">>" => {
                    let x = l as i64;
                    x.checked_shr(r as u32).unwrap_or(if x < 0 { -1 } else { 0 }) as f64
                }
                "|" => ((l as i64) | (r as i64)) as f64,
                "&" => ((l as i64) & (r as i64)) as f64,
                _ => ((l as i64) ^ (r as i64)) as f64,
            };
        }
    }

    fn unary(&mut self) -> Option<f64> {
        self.space();
        if self.i >= self.s.len() {
            return None;
        }
        match self.s.as_bytes()[self.i] {
            b'-' => {
                self.i += 1;
                return self.unary().map(|v| -v);
            }
            b'+' => {
                self.i += 1;
                return self.unary();
            }
            b'~' => {
                self.i += 1;
                return self.unary().map(|v| !(v as i64) as f64);
            }
            b'(' => {
                self.i += 1;
                let v = self.expr(0)?;
                self.space();
                if self.i >= self.s.len() || self.s.as_bytes()[self.i] != b')' {
                    return None;
                }
                self.i += 1;
                return Some(v);
            }
            _ => {}
        }
        let rest = &self.s[self.i..];
        if let Some(m) = NUM_LIT.captures(rest) {
            let whole = m[0].len();
            let lit = m[1].replace('\'', "");
            self.i += whole;
            if let Some(h) = lit.strip_prefix("0x").or_else(|| lit.strip_prefix("0X")) {
                return u64::from_str_radix(h, 16).ok().map(|n| n as f64);
            }
            if let Some(b) = lit.strip_prefix("0b").or_else(|| lit.strip_prefix("0B")) {
                return u64::from_str_radix(b, 2).ok().map(|n| n as f64);
            }
            return lit.strip_suffix('.').unwrap_or(lit.as_str()).parse::<f64>().ok();
        }
        if let Some(m) = IDENT.find(rest) {
            let name = m.as_str().to_string();
            self.i += name.len();
            match name.as_str() {
                "true" => return Some(1.0),
                "false" => return Some(0.0),
                _ => {}
            }
            // A function call, or a braced constructor, isn't something this evaluates.
            self.space();
            if self.i < self.s.len() && matches!(self.s.as_bytes()[self.i], b'(' | b'{') {
                return None;
            }
            let v = lookup_const(&name, self.consts)?;
            return eval_num_depth(&v, self.consts, self.depth + 1);
        }
        None
    }
}

/// Finds a name, trying it with fewer namespace parts: `Memory::MEM1_SIZE` is found as
/// `MEM1_SIZE`.
fn lookup_const(name: &str, consts: &HashMap<String, String>) -> Option<String> {
    let mut name = name;
    loop {
        if let Some(v) = consts.get(name) {
            return Some(v.clone());
        }
        name = name.split_once("::")?.1;
    }
}

/// Reads a C string literal (adjacent literals joined); `None` for anything else.
pub(crate) fn c_string(expr: &str) -> Option<String> {
    let mut expr = expr.trim();
    for pre in ["std::string_view(", "std::string(", "TinyString(", "SmallString("] {
        if let Some(inner) = expr.strip_prefix(pre).and_then(|r| r.strip_suffix(')')) {
            expr = inner.trim();
        }
    }
    if expr.starts_with("u8\"") {
        expr = &expr[2..];
    }
    if expr == "{}" || expr == "\"\"" {
        return Some(String::new());
    }
    let mut b: Vec<u8> = Vec::new();
    while !expr.is_empty() {
        let e = expr.as_bytes();
        if e[0] != b'"' {
            return None;
        }
        let mut i = 1;
        while i < e.len() && e[i] != b'"' {
            if e[i] == b'\\' && i + 1 < e.len() {
                i += 1;
                match e[i] {
                    b'n' => b.push(b'\n'),
                    b't' => b.push(b'\t'),
                    c => b.push(c),
                }
                i += 1;
                continue;
            }
            b.push(e[i]);
            i += 1;
        }
        if i >= e.len() {
            return None;
        }
        expr = expr[i + 1..].trim();
    }
    Some(String::from_utf8_lossy(&b).into_owned())
}
