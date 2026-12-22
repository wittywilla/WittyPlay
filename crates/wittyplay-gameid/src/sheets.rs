// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Disc description files: a cue sheet, a GD-ROM list, a playlist. They're text naming other files, so what
//! they prove comes from those files. Names in them can say anything, and none of them may lead outside the
//! folder the sheet is in.

use std::io::{self, BufRead, BufReader, Read};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::{Finding, Kind, ReadAt, sniff};

/// What one of these files lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sheet {
    /// Every file it names that's inside its own folder, in order.
    pub files: Vec<PathBuf>,
    /// The file holding the first data track: what a console reads.
    pub data: Option<PathBuf>,
    /// Every track is audio, so it's a music CD.
    pub audio_only: bool,
    /// The files it names that aren't there.
    pub missing: Vec<String>,
}

const WS: &str = r"[\t\n\x0c\r ]";
const NWS: &str = r"[^\t\n\x0c\r ]";

fn re(p: String) -> Regex {
    Regex::new(&p).unwrap_or_else(|e| panic!("pattern {p}: {e}"))
}

static CUE_FILE: LazyLock<Regex> = LazyLock::new(|| re(format!(r#"(?i)^{WS}*FILE{WS}+(?:"([^"]+)"|({NWS}+)){WS}+[A-Z0-9]+{WS}*$"#)));
static CUE_TRACK: LazyLock<Regex> = LazyLock::new(|| re(format!(r"(?i)^{WS}*TRACK{WS}+[0-9]+{WS}+([A-Z0-9/]+){WS}*$")));
static GDI_LINE: LazyLock<Regex> =
    LazyLock::new(|| re(format!(r#"^{WS}*[0-9]+{WS}+[0-9]+{WS}+([0-9]+){WS}+[0-9]+{WS}+(?:"([^"]+)"|({NWS}+)){WS}+[0-9]+{WS}*$"#)));
static TOC_FILE: LazyLock<Regex> = LazyLock::new(|| re(format!(r#"(?i)^{WS}*(?:DATA)?FILE{WS}+"([^"]+)""#)));

/// Where a sheet and what it names are kept: on this machine ([`Disk`]), or somewhere read a piece at a time.
pub trait Folder {
    /// The ordinary file a path names, as it's really spelled: the path itself, or the one file there whose name
    /// differs only in case.
    fn find(&self, path: &Path) -> Option<PathBuf>;
    /// A file, to read, and its size.
    fn open(&self, path: &Path) -> io::Result<(Box<dyn ReadAt + '_>, i64)>;
}

/// Files on this machine.
pub struct Disk;

impl Folder for Disk {
    fn find(&self, path: &Path) -> Option<PathBuf> {
        let is_file = |p: &Path| std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false);
        if is_file(path) {
            return Some(path.to_path_buf());
        }
        // What's found still has to be a file: this also finds a pipe, or a link to a device, by its own name.
        same_ignoring_case(&path.to_string_lossy()).map(PathBuf::from).filter(|p| is_file(p))
    }

    fn open(&self, path: &Path) -> io::Result<(Box<dyn ReadAt + '_>, i64)> {
        // Before opening it: opening a pipe waits for someone to write to it.
        if !std::fs::metadata(path)?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not an ordinary file"));
        }
        let f = std::fs::File::open(path)?;
        let m = f.metadata()?;
        if !m.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not an ordinary file"));
        }
        Ok((Box::new(f), m.len() as i64))
    }
}

/// Reads a `.cue`, `.gdi`, `.ccd`, `.toc` or `.m3u` on this machine: see [`read_sheet_in`].
pub fn read_sheet(path: &Path) -> io::Result<Sheet> {
    read_sheet_in(&Disk, path)
}

/// Reads a `.cue`, `.gdi`, `.ccd`, `.toc` or `.m3u`. It reads at most 1 MB and 2,000 lines. A `.ccd` names
/// nothing: its image is the `.img` beside it.
pub fn read_sheet_in(folder: &dyn Folder, path: &Path) -> io::Result<Sheet> {
    let (f, size) = folder.open(path)?;
    let mut text = vec![0; size.clamp(0, 1 << 20) as usize];
    let mut n = 0;
    while n < text.len() {
        match f.read_at(&mut text[n..], n as u64)? {
            0 => break,
            k => n += k,
        }
    }
    text.truncate(n);
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    parse_sheet(&ext, &name, &text[..], &dir, &|p| folder.find(p))
}

/// Joins `dir` and a name from a sheet, and tidies the result the way a path is cleaned: no `.`, no empty
/// parts, and `..` taking away the part before it.
fn clean_path(p: &str) -> String {
    let sep = MAIN_SEPARATOR;
    let p = if sep == '\\' { p.replace('/', "\\") } else { p.to_string() };
    let rooted = p.starts_with(sep);
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split(sep) {
        match part {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(l) if *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            x => parts.push(x),
        }
    }
    let body = parts.join(&sep.to_string());
    match (rooted, body.is_empty()) {
        (true, _) => format!("{sep}{body}"),
        (false, true) => ".".to_string(),
        (false, false) => body,
    }
}

/// Whether `full` (cleaned) is `dir` (cleaned) or inside it.
fn inside(dir: &str, full: &str) -> bool {
    let sep = MAIN_SEPARATOR;
    if full == dir {
        return true;
    }
    if dir == "." {
        return full != ".." && !full.starts_with(&format!("..{sep}"));
    }
    if dir.ends_with(sep) {
        return full.starts_with(dir);
    }
    full.starts_with(&format!("{dir}{sep}"))
}

/// The last part of a path: one of this machine's, or one of a library's, which has `/` on every system.
fn base_name(p: &str) -> &str {
    p.rsplit(['/', MAIN_SEPARATOR]).next().unwrap_or(p)
}

fn dir_name(p: &str) -> String {
    match p.rfind(MAIN_SEPARATOR) {
        Some(0) => MAIN_SEPARATOR.to_string(),
        Some(i) => clean_path(&p[..i]),
        None => ".".to_string(),
    }
}

fn from_sheet(raw: &str) -> String {
    raw.replace('\\', "/")
}

/// Does the work of [`read_sheet`] for a sheet from anywhere. `find` gives the file a path names, as
/// [`Folder::find`] does, given `dir` joined with what the sheet says. `ext` is the sheet's extension with its dot, and `name` its file name.
pub fn parse_sheet(ext: &str, name: &str, input: impl Read, dir: &Path, find: &dyn Fn(&Path) -> Option<PathBuf>) -> io::Result<Sheet> {
    let ext = ext.to_lowercase();
    let mut s = Sheet::default();
    let dir_clean = clean_path(&dir.to_string_lossy());
    let add = |s: &mut Sheet, raw: &str, data: bool| {
        let full = clean_path(&format!("{}{}{}", dir_clean, MAIN_SEPARATOR, from_sheet(raw)));
        if !inside(&dir_clean, &full) {
            return; // leads out of its folder: not something to read
        }
        // A sheet made on another machine may have written the case differently.
        let Some(full) = find(Path::new(&full)) else {
            s.missing.push(base_name(&full).to_string());
            return;
        };
        if data && s.data.is_none() {
            s.data = Some(full.clone());
        }
        s.files.push(full);
    };
    if ext == ".ccd" {
        let stem = match name.rfind('.') {
            Some(i) => &name[..i],
            None => name,
        };
        add(&mut s, &format!("{stem}.img"), true);
        return Ok(s);
    }
    let mut rd = BufReader::new(input);
    let mut last_file = String::new();
    let (mut tracks, mut audio) = (0, 0);
    let mut lines = 0;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = rd.by_ref().take(64 << 10).read_until(b'\n', &mut buf)?;
        if n == 0 || lines >= 2000 {
            break;
        }
        if buf.last() != Some(&b'\n') && n >= 64 << 10 {
            break; // a line too long to be one: what a scanner would stop at
        }
        lines += 1;
        if buf.last() == Some(&b'\n') {
            buf.pop();
        }
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
        let text = String::from_utf8_lossy(&buf);
        let line = text.strip_prefix('\u{feff}').unwrap_or(&text).trim();
        match ext.as_str() {
            ".cue" => {
                if let Some(m) = CUE_FILE.captures(line) {
                    last_file = m.get(1).or(m.get(2)).map_or("", |g| g.as_str()).to_string();
                    add(&mut s, &last_file, false);
                } else if let Some(m) = CUE_TRACK.captures(line) {
                    tracks += 1;
                    if m[1].eq_ignore_ascii_case("AUDIO") {
                        audio += 1;
                    } else if s.data.is_none() && !last_file.is_empty() {
                        s.data = last_data(&s, &last_file);
                    }
                }
            }
            ".gdi" => {
                if let Some(m) = GDI_LINE.captures(line) {
                    tracks += 1;
                    let file = m.get(2).or(m.get(3)).map_or("", |g| g.as_str()).to_string();
                    if &m[1] == "0" {
                        audio += 1;
                        add(&mut s, &file, false);
                    } else {
                        add(&mut s, &file, true);
                    }
                }
            }
            ".toc" => {
                if let Some(m) = TOC_FILE.captures(line) {
                    add(&mut s, &m[1], true);
                }
            }
            _ => {
                // a playlist
                if !line.is_empty() && !line.starts_with('#') {
                    add(&mut s, line, true);
                }
            }
        }
    }
    s.audio_only = tracks > 0 && audio == tracks;
    Ok(s)
}

/// Finds a file just listed, under the name it was found by.
fn last_data(s: &Sheet, raw: &str) -> Option<PathBuf> {
    let want = from_sheet(raw);
    let want = want.rsplit('/').next().unwrap_or(&want).to_lowercase();
    s.files.iter().rev().find(|f| base_name(&f.to_string_lossy()).to_lowercase() == want).cloned()
}

fn same_ignoring_case(full: &str) -> Option<String> {
    let (dir, want) = (dir_name(full), base_name(full).to_lowercase());
    for e in std::fs::read_dir(&dir).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.to_lowercase() == want && !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            return Some(clean_path(&format!("{dir}{MAIN_SEPARATOR}{n}")));
        }
    }
    None
}

/// Opens a file on this machine and says what it is: see [`sniff_in`].
pub fn sniff_file(path: &Path) -> io::Result<Finding> {
    sniff_in(&Disk, path)
}

/// Opens a file and says what it is. A sheet is judged by what it names.
pub fn sniff_in(folder: &dyn Folder, path: &Path) -> io::Result<Finding> {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("cue" | "gdi" | "ccd" | "toc" | "m3u") => sniff_sheet(folder, path, 0),
        _ => sniff_plain(folder, path),
    }
}

fn sniff_plain(folder: &dyn Folder, path: &Path) -> io::Result<Finding> {
    match folder.open(path) {
        Ok((f, size)) => Ok(sniff(&*f, size)),
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => Ok(Finding { kind: Kind::Other, ..Finding::default() }),
        Err(e) => Err(e),
    }
}

fn sniff_sheet(folder: &dyn Folder, path: &Path, depth: u32) -> io::Result<Finding> {
    let sheet = match read_sheet_in(folder, path) {
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => return Ok(Finding { kind: Kind::Other, ..Finding::default() }),
        r => r?,
    };
    let base = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if sheet.audio_only {
        return Ok(Finding {
            kind: Kind::Audio,
            proof: format!("{base} lists only audio tracks, so it's a music CD."),
            ..Finding::default()
        });
    }
    let missing_proof = |m: &[String]| format!("{base} names {}, which isn't there.", short(m).join(", "));
    let Some(data) = &sheet.data else {
        if !sheet.missing.is_empty() {
            return Ok(Finding { kind: Kind::Data, proof: missing_proof(&sheet.missing), ..Finding::default() });
        }
        return Ok(Finding::proof_only(format!("{base} doesn't name anything to read.")));
    };
    let ext = data.extension().map(|e| e.to_string_lossy().to_lowercase());
    let mut inner = match ext.as_deref() {
        Some("cue" | "gdi" | "ccd" | "toc") => {
            if depth > 0 {
                return Ok(Finding::default());
            }
            sniff_sheet(folder, data, depth + 1)?
        }
        _ => sniff_plain(folder, data)?,
    };
    if !sheet.missing.is_empty() {
        inner.kind = Kind::Data;
        inner.proof = missing_proof(&sheet.missing);
    }
    Ok(inner)
}

fn short(list: &[String]) -> Vec<String> {
    if list.len() <= 3 {
        return list.to_vec();
    }
    let mut v = list[..3].to_vec();
    v.push("and others".to_string());
    v
}
