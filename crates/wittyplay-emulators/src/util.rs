// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small helpers shared by the modules: path rules, globbing and atomic writes, each as the Go
//! standard library has them.

use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};

/// Go's `filepath.IsLocal`: a relative path that stays inside the folder it's joined to.
pub fn is_local(p: &str) -> bool {
    if p.is_empty() {
        return false;
    }
    #[cfg(windows)]
    let p = &p.replace('/', "\\");
    let mut depth: i32 = 0;
    for c in Path::new(p).components() {
        match c {
            Component::Normal(n) => {
                #[cfg(windows)]
                if is_reserved_name(&n.to_string_lossy()) {
                    return false;
                }
                let _ = n;
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

#[cfg(windows)]
fn is_reserved_name(n: &str) -> bool {
    let base = n.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT")) && base.len() == 4 && base.as_bytes()[3].is_ascii_digit())
}

/// Go's `path.Clean` of a slash path.
pub fn clean_slash(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let rooted = p.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            x => out.push(x),
        }
    }
    let j = out.join("/");
    match (rooted, j.is_empty()) {
        (true, _) => format!("/{j}"),
        (false, true) => ".".into(),
        (false, false) => j,
    }
}

/// A syntax error in a pattern for [`path_match`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadPattern;

/// Checks a pattern's syntax the way Go's `path.Match` does.
fn check_pattern(p: &[char]) -> std::result::Result<(), BadPattern> {
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '\\' => {
                i += 1;
                if i >= p.len() {
                    return Err(BadPattern);
                }
                i += 1;
            }
            '[' => {
                i += 1;
                if p.get(i) == Some(&'^') {
                    i += 1;
                }
                let mut nrange = 0;
                loop {
                    if p.get(i) == Some(&']') && nrange > 0 {
                        i += 1;
                        break;
                    }
                    let (_, ni) = class_char(p, i)?;
                    i = ni;
                    if p.get(i) == Some(&'-') {
                        let (_, ni) = class_char(p, i + 1)?;
                        i = ni;
                    }
                    nrange += 1;
                }
            }
            _ => i += 1,
        }
    }
    Ok(())
}

/// One character of a class, with `\` escapes; returns it and the index after.
fn class_char(p: &[char], i: usize) -> std::result::Result<(char, usize), BadPattern> {
    match p.get(i) {
        None | Some('-') | Some(']') => Err(BadPattern),
        Some('\\') => match p.get(i + 1) {
            Some(&c) => Ok((c, i + 2)),
            None => Err(BadPattern),
        },
        Some(&c) => Ok((c, i + 1)),
    }
}

fn matches_here(p: &[char], n: &[char]) -> bool {
    let Some(&c) = p.first() else { return n.is_empty() };
    match c {
        '*' => {
            let mut k = 0;
            loop {
                if matches_here(&p[1..], &n[k..]) {
                    return true;
                }
                if k < n.len() && n[k] != '/' {
                    k += 1;
                } else {
                    return false;
                }
            }
        }
        '?' => n.first().is_some_and(|&x| x != '/') && matches_here(&p[1..], &n[1..]),
        '[' => {
            let Some(&x) = n.first() else { return false };
            let mut i = 1;
            let neg = p.get(i) == Some(&'^');
            if neg {
                i += 1;
            }
            let mut hit = false;
            let mut nrange = 0;
            loop {
                if p.get(i) == Some(&']') && nrange > 0 {
                    i += 1;
                    break;
                }
                let Ok((lo, ni)) = class_char(p, i) else { return false };
                i = ni;
                let mut hi = lo;
                if p.get(i) == Some(&'-') {
                    let Ok((h, ni)) = class_char(p, i + 1) else { return false };
                    hi = h;
                    i = ni;
                }
                if lo <= x && x <= hi {
                    hit = true;
                }
                nrange += 1;
            }
            hit != neg && matches_here(&p[i..], &n[1..])
        }
        '\\' => p.get(1).is_some_and(|&l| n.first() == Some(&l)) && matches_here(&p[2..], &n[1..]),
        l => n.first() == Some(&l) && matches_here(&p[1..], &n[1..]),
    }
}

/// Go's `path.Match`: `*`, `?` and `[class]` over a slash path, with `\` escaping. A malformed
/// pattern is an error whatever the name.
pub fn path_match(pattern: &str, name: &str) -> std::result::Result<bool, BadPattern> {
    let p: Vec<char> = pattern.chars().collect();
    check_pattern(&p)?;
    let n: Vec<char> = name.chars().collect();
    Ok(matches_here(&p, &n))
}

fn has_meta(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// Go's `filepath.Glob`: the paths that match a pattern whose parts may hold `*`, `?` and
/// `[class]`, sorted within each folder. A part without any is taken as it is and must exist.
pub fn glob(pattern: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = vec![PathBuf::new()];
    let mut first = true;
    for comp in Path::new(pattern).components() {
        let mut next = Vec::new();
        match comp {
            Component::Normal(name) => {
                let s = name.to_string_lossy();
                for base in &paths {
                    if !has_meta(&s) {
                        next.push(base.join(name));
                        continue;
                    }
                    let dir = if base.as_os_str().is_empty() { Path::new(".") } else { base.as_path() };
                    let Ok(rd) = fs::read_dir(dir) else { continue };
                    let mut names: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
                    names.sort();
                    for n in names {
                        if path_match(&s, &n.to_string_lossy()).unwrap_or(false) {
                            next.push(base.join(n));
                        }
                    }
                }
            }
            other => {
                for base in &paths {
                    next.push(base.join(other.as_os_str()));
                }
            }
        }
        paths = next;
        first = false;
    }
    let _ = first;
    paths.retain(|p| !p.as_os_str().is_empty() && fs::symlink_metadata(p).is_ok());
    paths
}

/// Go's `os.Expand` with the environment: `$NAME` and `${NAME}`.
pub fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '$' && i + 1 < b.len() {
            if b[i + 1] == '{' {
                if let Some(end) = b[i + 2..].iter().position(|&c| c == '}') {
                    let name: String = b[i + 2..i + 2 + end].iter().collect();
                    out.push_str(&std::env::var(&name).unwrap_or_default());
                    i += end + 3;
                    continue;
                }
            } else if b[i + 1].is_ascii_alphanumeric() || b[i + 1] == '_' {
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '_') {
                    j += 1;
                }
                let name: String = b[i + 1..j].iter().collect();
                out.push_str(&std::env::var(&name).unwrap_or_default());
                i = j;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// A random 16-character hex string, for names that mustn't clash.
pub fn rand_hex() -> String {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        b = (t as u64).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Replaces a file in one step: written to a temporary name beside it, synced, then renamed. A
/// new file gets `mode` on systems that have modes.
pub fn write_atomic(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".tmp-{}", rand_hex()));
    let res = (|| -> std::io::Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut f = opts.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_local_follows_go() {
        assert!(is_local("a/b"));
        assert!(is_local("a/../b"));
        assert!(is_local("."));
        assert!(!is_local(""));
        assert!(!is_local("../a"));
        assert!(!is_local("a/../../b"));
        assert!(!is_local("/etc"));
    }

    #[test]
    fn path_match_follows_go() {
        assert_eq!(path_match("ryujinx-*.AppImage", "ryujinx-1.2-x.AppImage"), Ok(true));
        assert_eq!(path_match("a?c", "abc"), Ok(true));
        assert_eq!(path_match("a*", "a/b"), Ok(false));
        assert_eq!(path_match("[a-c]x", "bx"), Ok(true));
        assert_eq!(path_match("[^a-c]x", "bx"), Ok(false));
        assert_eq!(path_match("a[", ""), Err(BadPattern));
        assert_eq!(path_match("a\\", ""), Err(BadPattern));
        assert_eq!(path_match("x", ""), Ok(false));
        assert_eq!(path_match("", ""), Ok(true));
    }

    #[test]
    fn clean_slash_follows_go() {
        assert_eq!(clean_slash("a/./b//c"), "a/b/c");
        assert_eq!(clean_slash("a/../.."), "..");
        assert_eq!(clean_slash("../a"), "../a");
        assert_eq!(clean_slash(""), ".");
    }
}
