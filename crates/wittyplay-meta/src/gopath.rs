// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Lexical path helpers that behave as Go's `path` and `filepath` do, so that a library path
//! sorts the same way in Rust as it did in Go. Paths here use `/`.

/// Go's `path.Clean`.
pub fn clean(p: &str) -> String {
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
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

/// Go's `path.Dir`.
pub fn dir(p: &str) -> String {
    let i = p.rfind('/').map_or(0, |i| i + 1);
    clean(&p[..i])
}

/// Go's `path.Base`.
pub fn base(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let p = p.trim_end_matches('/');
    if p.is_empty() {
        return "/".into();
    }
    p[p.rfind('/').map_or(0, |i| i + 1)..].to_string()
}

/// Go's `path.Ext`: from the last dot of the last element.
pub fn ext(p: &str) -> &str {
    for (i, c) in p.char_indices().rev() {
        if c == '/' {
            break;
        }
        if c == '.' {
            return &p[i..];
        }
    }
    ""
}

/// Go's `filepath.Base` on this platform's separators (a path with `\` is read as `/` on Windows).
pub fn file_base(p: &str) -> String {
    if cfg!(windows) { base(&p.replace('\\', "/")) } else { base(p) }
}

/// Go's `filepath.Ext`.
pub fn file_ext(p: &str) -> String {
    if cfg!(windows) { ext(&p.replace('\\', "/")).to_string() } else { ext(p).to_string() }
}
