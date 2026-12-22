// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A path worked on as text, never looked up on the disk: a library's paths, and those inside an
//! archive. Paths here use `/` on every system.

/// A path with no empty part, no `.` and no `..` that could be worked out; "" is `.`. On Windows a `\\` is a
/// separator too and comes out as `/`, so every helper here can split on `/` alone.
pub fn clean(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    #[cfg(windows)]
    let owned = p.replace('\\', "/");
    #[cfg(windows)]
    let p = owned.as_str();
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

/// A path that comes from the system, written with `/` as paths inside are: on Windows a `\\`
/// becomes `/`.
pub fn inner(p: &str) -> String {
    if cfg!(windows) { p.replace('\\', "/") } else { p.to_string() }
}

/// The folder a path is in, cleaned: `.` for a name alone.
pub fn dir(p: &str) -> String {
    let i = p.rfind('/').map_or(0, |i| i + 1);
    clean(&p[..i])
}

/// The last name of a path: `.` for "", `/` for the root.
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

/// A path's ending, from the last dot of its last name, with the dot; "" for none.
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

/// [`base`] of a path as this system writes it.
pub fn file_base(p: &str) -> String {
    if cfg!(windows) { base(&p.replace('\\', "/")) } else { base(p) }
}

/// [`ext`] of a path as this system writes it.
pub fn file_ext(p: &str) -> String {
    if cfg!(windows) { ext(&p.replace('\\', "/")).to_string() } else { ext(p).to_string() }
}

/// [`dir`] of a path as this system writes it.
pub fn file_dir(p: &str) -> String {
    if cfg!(windows) { dir(&p.replace('\\', "/")) } else { dir(p) }
}

/// Two paths, one after the other, cleaned.
pub fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        return clean(b);
    }
    if b.is_empty() {
        return clean(a);
    }
    clean(&format!("{a}/{b}"))
}
