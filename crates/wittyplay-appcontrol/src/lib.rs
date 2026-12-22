// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Windows' Smart App Control: whether it's on, whether the programs and libraries about to be
//! installed are signed so that it would let them run, and how to say so when it blocks one. On
//! other systems it has nothing to say.
//!
//! Smart App Control lets a program or DLL load only if Microsoft's reputation service knows it, or
//! it's signed by a publisher Windows trusts. There's no exception for one program, and once turned
//! off it can't be turned on again without reinstalling Windows, so nothing here ever suggests
//! turning it off.

// Reading the registry and asking Windows to verify a signature are system calls.
#![allow(unsafe_code)]

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
use other as sys;

/// Smart App Control is off.
pub const OFF: &str = "off";
/// Smart App Control is on.
pub const ON: &str = "on";
/// Smart App Control is watching, not blocking yet: it turns itself on or off later.
pub const EVALUATION: &str = "evaluation";

/// Smart App Control's state on this computer, as Windows Security names it, or "" where there's no
/// such thing (not Windows, or a Windows without it).
pub fn state() -> &'static str {
    sys::state()
}

/// Says the state for people.
pub fn words(s: &str) -> &'static str {
    match s {
        ON => "On",
        EVALUATION => "Evaluation: Windows is watching which programs run, and will turn it on or off by itself",
        OFF => "Off",
        _ => "",
    }
}

/// Reports whether the file is a Windows program or library, by its first bytes rather than its
/// name, so a renamed DLL isn't missed.
pub fn is_pe(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else { return false };
    let mut head = [0u8; 64];
    if f.read_exact(&mut head).is_err() || head[0] != b'M' || head[1] != b'Z' {
        return false;
    }
    let off = u32::from_le_bytes([head[0x3c], head[0x3d], head[0x3e], head[0x3f]]) as u64;
    if !(64..=1 << 20).contains(&off) {
        return false;
    }
    let mut sig = [0u8; 4];
    if read_exact_at(&mut f, &mut sig, off).is_err() {
        return false;
    }
    sig == *b"PE\0\0"
}

#[cfg(unix)]
fn read_exact_at(f: &mut File, buf: &mut [u8], off: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, off)
}

#[cfg(windows)]
fn read_exact_at(f: &mut File, buf: &mut [u8], off: u64) -> io::Result<()> {
    use std::io::{Seek, SeekFrom};
    f.seek(SeekFrom::Start(off))?;
    f.read_exact(buf)
}

/// Lists the Windows programs and libraries under `dir` (or `dir` itself, if it's a file) that
/// Windows' own check doesn't find signed by a publisher it trusts, as paths relative to `dir`,
/// sorted, with `/` as the separator. Elsewhere it lists nothing.
pub fn unsigned(dir: &Path) -> io::Result<Vec<String>> {
    if !sys::CAN_VERIFY {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let meta = fs::symlink_metadata(dir)?;
    if meta.is_dir() {
        walk(dir, dir, &mut out)?;
    } else if meta.file_type().is_file() {
        check_file(dir, dir, &mut out);
    }
    out.sort();
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        let p = entry.path();
        if ft.is_dir() {
            walk(root, &p, out)?;
        } else if ft.is_file() {
            check_file(root, &p, out);
        }
    }
    Ok(())
}

fn check_file(root: &Path, p: &Path, out: &mut Vec<String>) {
    if !is_pe(p) || sys::verify(p).is_ok() {
        return;
    }
    let rel = match p.strip_prefix(root) {
        Ok(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        _ => p.file_name().map(Into::into).unwrap_or_else(|| p.to_path_buf()),
    };
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    out.push(parts.join("/"));
}

/// The answer when Smart App Control would block, or has blocked, a file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Blocked {
    /// "this module", "this core".
    pub what: String,
    /// The files it would block, or did.
    pub files: Vec<String>,
    /// Windows refused to start it, rather than a check before installing.
    pub ran: bool,
    /// What to do instead.
    pub fix: String,
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut files = &self.files[..];
        let mut more = String::new();
        if files.len() > 3 {
            more = format!(" and {} more", files.len() - 3);
            files = &files[..3];
        }
        let names = format!("{}{}", files.join(", "), more);
        let mut s;
        if self.ran {
            s = format!("Windows' Smart App Control blocked {names}: it isn't signed by a publisher Windows trusts.");
        } else {
            let (verb, it) = if self.files.len() > 1 { ("aren't", "them") } else { ("isn't", "it") };
            s = format!(
                "Windows' Smart App Control is on, and {names} in {} {verb} signed by a publisher Windows trusts, so Windows would block {it}. Nothing was installed.",
                self.what
            );
        }
        if !self.fix.is_empty() {
            s.push(' ');
            s.push_str(&self.fix);
        }
        s.push_str(" Turning Smart App Control off isn't the answer: Windows can't turn it back on without being reinstalled. Help, Troubleshooting, Smart App Control has more.");
        f.write_str(&s)
    }
}

impl std::error::Error for Blocked {}

/// Why [`check_install`] refused.
#[derive(Debug)]
pub enum CheckError {
    /// Smart App Control is on and the files are unsigned.
    Blocked(Blocked),
    /// The signatures couldn't be checked.
    Check {
        /// What was being checked, as "this module".
        what: String,
        /// Why not.
        source: io::Error,
    },
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blocked(b) => b.fmt(f),
            Self::Check { what, source } => write!(f, "checking the signatures of {what}: {source}"),
        }
    }
}

impl std::error::Error for CheckError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Blocked(b) => Some(b),
            Self::Check { source, .. } => Some(source),
        }
    }
}

/// Answers before files are installed: a [`Blocked`] when Smart App Control is on and any program
/// or library under `dir` isn't signed, otherwise `Ok`. While Smart App Control is only in
/// evaluation, it blocks nothing, so neither does this.
pub fn check_install(dir: &Path, what: &str, fix: &str) -> Result<(), CheckError> {
    check_install_in(state(), dir, what, fix)
}

/// [`check_install`] for a given state: the seam tests use, as they can't turn Smart App Control on.
pub fn check_install_in(state: &str, dir: &Path, what: &str, fix: &str) -> Result<(), CheckError> {
    if state != ON {
        return Ok(());
    }
    let files = unsigned(dir).map_err(|source| CheckError::Check { what: what.to_string(), source })?;
    if files.is_empty() {
        return Ok(());
    }
    Err(CheckError::Blocked(Blocked { what: what.to_string(), files, ran: false, fix: fix.to_string() }))
}

/// Turns a failure to start the program at `path` into a [`Blocked`] when Windows refused it for
/// its application control policy, which is what Smart App Control does. For any other error it
/// returns `None`: use the error as it is. An error that already carries a [`Blocked`] gives that.
pub fn explain(err: &(dyn std::error::Error + 'static), path: &Path, fix: &str) -> Option<Blocked> {
    if !policy_block(err) {
        return None;
    }
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(b) = e.downcast_ref::<Blocked>() {
            return Some(b.clone());
        }
        cur = e.source();
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Some(Blocked { what: String::new(), files: vec![name], ran: true, fix: fix.to_string() })
}

/// Reports whether an error in the chain is one of Windows' answers for an application control
/// refusal.
fn policy_block(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(io) = e.downcast_ref::<io::Error>()
            && io.raw_os_error().is_some_and(sys::is_policy_errno)
        {
            return true;
        }
        cur = e.source();
    }
    false
}

#[cfg(test)]
mod tests;
