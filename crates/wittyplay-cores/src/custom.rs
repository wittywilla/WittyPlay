// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Custom cores: libretro cores an administrator brings themselves. Everything that touches the disk
//! is in this file, and nothing here ever loads one: the server test-loads it through the runner's
//! probe, in a runner process, before anyone can use it.
//!
//! A core moves through two places:
//!
//! ```text
//! <dir>/.staging/<token>/      where a file waits while it's tested and looked at
//! <dir>/<id>/<sha12>/          a version someone approved, never changed afterwards
//! ```
//!
//! Keeping each version in its own folder means replacing a core can't touch a game running on the
//! old file, and rolling back is only a matter of pointing at it again.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use sha2::{Digest, Sha256};
use url::{Host, Url};
use wittyplay_core::consoles;

use crate::binfmt::{Binary, read_binary};
use crate::coreinfo::{Info, MAX_INFO_SIZE, parse_info};
use crate::fetch::{Fetch, FetchError, FetchRequest, status_line};
use crate::manager::is_local;
use crate::util::{
    Error, Result, err, file_name, hex, library_ext, path_exists, random_hex, reserved_name, set_mode, valid_id, write_file,
};

/// The `source` of a custom core.
pub const SOURCE_CUSTOM: &str = "custom";

/// Bound what adding a core can cost. They're fields so a test can make a "huge file" without
/// writing a gigabyte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// One core file.
    pub library: u64,
    /// One upload or download, zipped or not.
    pub package: u64,
    /// Everything a package unpacks to.
    pub unpack: u64,
    /// How many files a package may hold.
    pub entries: usize,
}

/// Above the largest cores people really use, which reach several hundred megabytes.
pub const DEFAULT_LIMITS: Limits = Limits { library: 1 << 30, package: 3 << 29, unpack: 4 << 30, entries: 20000 };

/// The folder custom cores live in.
pub struct CustomStore {
    /// `<data>/gaming/custom-cores`.
    pub dir: PathBuf,
    /// The BIOS folder a package's `system/` files go to; empty for none.
    pub system: PathBuf,
    /// Folders where an administrator may have put core files; the first is this server's own.
    pub placed: Vec<PathBuf>,
    /// The limits; [`DEFAULT_LIMITS`] when `library` is 0.
    pub limits: Limits,
    /// Fetches addresses. It must refuse private addresses when it connects, because a name can
    /// resolve to anything. There's deliberately no default.
    pub client: Option<Arc<dyn Fetch>>,
}

/// A file waiting to be approved.
#[derive(Debug, Clone)]
pub struct Staged {
    /// Names the stage.
    pub token: String,
    /// The whole of this stage.
    pub dir: PathBuf,
    /// The core file inside it.
    pub library: PathBuf,
    /// What it was called.
    pub orig_name: String,
    /// Its hash.
    pub sha256: String,
    /// The hash of the file as it arrived, for comparing with a published hash.
    pub download_sha: String,
    /// Its size.
    pub size: u64,
    /// What its headers say.
    pub binary: Binary,
    /// The file mentions graphics APIs, so it might want a card.
    pub gpu_hint: bool,
    /// Its info file, if it came with one.
    pub info: Option<Info>,
    /// Whether it came with an info file.
    pub has_info: bool,
    /// Files in its `assets/` folder.
    pub assets: usize,
    /// Files in its `system/` folder.
    pub system: usize,
    /// What the package held that was left out.
    pub ignored: Vec<String>,
    /// `upload`, `url` or `placed`.
    pub source: String,
    /// The address it came from.
    pub source_url: String,
    /// The file it came from, when picked from a folder we own.
    pub placed: PathBuf,
    /// When it was staged.
    pub created: SystemTime,
}

/// Zip entries as an index and a name.
type Entries = Vec<(usize, String)>;

/// How long a download may sit with nothing arriving.
pub const FETCH_IDLE: Duration = Duration::from_secs(60);

/// What a core's info file is called inside its version folder.
const INFO_FILE: &str = "core.info";

fn is_library_ext(ext: &str) -> bool {
    matches!(ext, ".dll" | ".so" | ".dylib")
}

/// The extension of the last element of a path, with its dot, as Go's `Ext` finds it.
fn ext_of(s: &str) -> &str {
    for (i, c) in s.char_indices().rev() {
        if c == '/' {
            break;
        }
        if c == '.' {
            return &s[i..];
        }
    }
    ""
}

fn lower_ext(s: &str) -> String {
    ext_of(s).to_lowercase()
}

fn remove_all(p: &Path) -> io::Result<()> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Refuses a name that tries to mean a path. Names are never used to build a path to write to, but
/// one trying this isn't an honest mistake, so it doesn't get quietly cleaned up and accepted
/// either.
pub fn check_file_name(name: &str) -> Result<()> {
    let bad = || err::<()>("That file name can't be used.");
    if name.is_empty() || name.len() > 200 {
        return bad();
    }
    if name.contains(['/', '\\', ':', '\0']) || name == "." || name == ".." || name.contains("..") {
        return err("A file name can't name folders or climb out of one.");
    }
    if name.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f) {
        return bad();
    }
    if name.starts_with('.') || name.ends_with('.') || name.ends_with(' ') || reserved_name(name) {
        return bad();
    }
    Ok(())
}

fn too_large(max: u64) -> Error {
    Error(format!("This file is larger than the {} MB a core may be.", max >> 20))
}

/// Words only a program that draws with a graphics card has reason to contain. A hit means
/// "might", which is all that can be said without a game running.
const GPU_HINTS: [&[u8]; 3] = [b"vkCreateInstance", b"glCreateShader", b"glCreateProgram"];

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    let (first, n) = (needle[0], needle.len());
    let mut i = 0;
    while let Some(p) = hay[i..].iter().position(|b| *b == first) {
        let at = i + p;
        if at + n > hay.len() {
            return false;
        }
        if &hay[at..at + n] == needle {
            return true;
        }
        i = at + 1;
    }
    false
}

/// Reads a file whole, once, for its hash, its size and whether it mentions graphics APIs.
fn hash_and_scan(p: &Path) -> io::Result<(String, u64, bool)> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    const KEEP: usize = 32;
    let mut buf = vec![0u8; 1 << 20];
    let mut tail: Vec<u8> = Vec::new();
    let (mut size, mut gpu) = (0u64, false);
    loop {
        let n = match f.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
        if !gpu {
            let mut window = std::mem::take(&mut tail);
            window.extend_from_slice(&buf[..n]);
            gpu = GPU_HINTS.iter().any(|w| contains(&window, w));
            let from = window.len().saturating_sub(KEEP);
            tail = window[from..].to_vec();
        }
    }
    Ok((hex(&h.finalize()), size, gpu))
}

/// A file's SHA-256.
pub fn hash_file(p: &Path) -> io::Result<String> {
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    io::copy(&mut f, &mut h)?;
    Ok(hex(&h.finalize()))
}

fn create_new(p: &Path, mode: u32) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    set_mode(&mut o, mode);
    o.open(p)
}

impl CustomStore {
    fn limits(&self) -> Limits {
        if self.limits.library == 0 { DEFAULT_LIMITS } else { self.limits }
    }

    fn staging_dir(&self) -> PathBuf {
        self.dir.join(".staging")
    }

    /// Removes whatever was left waiting; a stage doesn't outlive a restart.
    pub fn clear_staging(&self) {
        let _ = remove_all(&self.staging_dir());
    }

    /// Removes a stage.
    pub fn discard(&self, s: &Staged) {
        let _ = remove_all(&s.dir);
    }

    fn new_stage(&self) -> Result<(String, PathBuf)> {
        let token = random_hex(16)?;
        let dir = self.staging_dir().join(&token);
        fs::create_dir_all(dir.join("v"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
        Ok((token, dir))
    }

    /// Takes a core or a zip from an upload, up to the size limit. Nothing is held in memory: a
    /// low-end server with a large core still has its RAM.
    pub fn stage_reader<R: Read>(&self, r: R, name: &str) -> Result<Staged> {
        check_file_name(name)?;
        let ext = lower_ext(name);
        if !is_library_ext(&ext) && ext != ".zip" {
            return err(format!("A core is a file ending in {}, or a .zip holding one. This is neither.", library_ext()));
        }
        let mut s = self.begin(r, name)?;
        s.source = "upload".into();
        Ok(s)
    }

    /// Writes the incoming file to a new stage, then works out what it is.
    fn begin<R: Read>(&self, r: R, name: &str) -> Result<Staged> {
        let (token, dir) = self.new_stage()?;
        let result = self.begin_in(r, name, &token, &dir);
        if result.is_err() {
            let _ = remove_all(&dir);
        }
        result
    }

    fn begin_in<R: Read>(&self, r: R, name: &str, token: &str, dir: &Path) -> Result<Staged> {
        let incoming = dir.join("incoming");
        let mut f = create_new(&incoming, 0o600)?;
        let max = self.limits().package;
        let mut sum = Sha256::new();
        let mut n: u64 = 0;
        let mut limited = r.take(max + 1);
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let k = match limited.read(&mut buf) {
                Ok(0) => break,
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            sum.update(&buf[..k]);
            f.write_all(&buf[..k])?;
            n += k as u64;
        }
        f.flush()?;
        drop(f);
        if n > max {
            return Err(too_large(max));
        }
        let mut s = self.identify(token, dir, &incoming, name)?;
        s.download_sha = hex(&sum.finalize());
        Ok(s)
    }

    /// Sorts out a stage's incoming file: unpacks it if it's a zip, then reads the core's headers
    /// and hash.
    fn identify(&self, token: &str, dir: &Path, incoming: &Path, name: &str) -> Result<Staged> {
        let mut s = Staged {
            token: token.into(),
            dir: dir.into(),
            library: PathBuf::new(),
            orig_name: name.into(),
            sha256: String::new(),
            download_sha: String::new(),
            size: 0,
            binary: Binary::default(),
            gpu_hint: false,
            info: None,
            has_info: false,
            assets: 0,
            system: 0,
            ignored: Vec::new(),
            source: String::new(),
            source_url: String::new(),
            placed: PathBuf::new(),
            created: SystemTime::now(),
        };
        let mut head = [0u8; 4];
        {
            let mut f = File::open(incoming)?;
            let _ = f.read(&mut head);
        }
        let version = dir.join("v");
        if &head == b"PK\x03\x04" {
            self.unpack(incoming, &version, &mut s)?;
            let _ = fs::remove_file(incoming);
        } else {
            if fs::metadata(incoming).map(|m| m.len() > self.limits().library).unwrap_or(false) {
                return Err(too_large(self.limits().library));
            }
            let base = Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let base = if is_library_ext(&lower_ext(&base)) { base } else { format!("core{}", library_ext()) };
            s.orig_name = base.clone();
            s.library = version.join(&base);
            fs::rename(incoming, &s.library)?;
        }
        let bin = read_binary(&s.library)?;
        let why = bin.refusal();
        if !why.is_empty() {
            return err(why);
        }
        s.binary = bin;
        (s.sha256, s.size, s.gpu_hint) = hash_and_scan(&s.library)?;
        Ok(s)
    }

    /// Takes a package apart. Its layout is:
    ///
    /// ```text
    /// <name>_libretro.<ext>   the core, at the top
    /// <name>_libretro.info    its info file, optional
    /// assets/...              files only this core sees
    /// system/...              files for the BIOS folder
    /// ```
    ///
    /// Everything else is ignored, not unpacked. One entry that tries anything odd refuses the
    /// whole package, because an honest package has no reason to.
    fn unpack(&self, zip_path: &Path, version: &Path, s: &mut Staged) -> Result<()> {
        let lim = self.limits();
        let cant_read = |e: &dyn std::fmt::Display| Error(format!("this .zip can't be read: {e}"));
        let file = File::open(zip_path)?;
        let mut zr = zip::ZipArchive::new(file).map_err(|e| cant_read(&e))?;
        if zr.len() > lim.entries {
            return err(format!("this package holds more than {} files", lim.entries));
        }
        let mut seen: Vec<String> = Vec::new();
        let (mut mine, mut infos, mut keep): (Entries, Entries, Entries) = Default::default();
        let mut foreign: Vec<String> = Vec::new();
        for i in 0..zr.len() {
            let (name, regular) = {
                let f = zr.by_index_raw(i).map_err(|e| cant_read(&e))?;
                let regular = f.unix_mode().is_none_or(|m| matches!(m & 0o170000, 0 | 0o100000));
                (f.name().to_string(), regular)
            };
            let is_dir = name.ends_with('/');
            let clean = name.strip_suffix('/').unwrap_or(&name).to_string();
            if let Err(e) = check_entry_name(&clean) {
                return err(format!("this package has a file called {name:?}, which {e}"));
            }
            if !is_dir && !regular {
                return err(format!("this package has a link or special file ({name:?}), which isn't allowed"));
            }
            let lower = clean.to_lowercase();
            if seen.contains(&lower) {
                return err(format!("this package names {name:?} twice"));
            }
            seen.push(lower.clone());
            if is_dir {
                continue;
            }
            let top = !clean.contains('/');
            let ext = lower_ext(&clean);
            if top && is_library_ext(&ext) && ext == library_ext() {
                mine.push((i, name));
            } else if top && is_library_ext(&ext) {
                foreign.push(name);
            } else if top && ext == ".info" {
                infos.push((i, name));
            } else if lower.starts_with("assets/") || lower.starts_with("system/") {
                keep.push((i, name));
            } else if s.ignored.len() < 20 {
                s.ignored.push(clean);
            }
        }
        if mine.len() > 1 {
            return err("this package holds several cores; add them one at a time");
        }
        if mine.is_empty() && !foreign.is_empty() {
            return err(format!(
                "this package holds a core for another kind of computer ({}). Cores for this server end in {}",
                foreign[0],
                library_ext()
            ));
        }
        if mine.is_empty() {
            return err(format!("there's no core in this package: it should hold a file ending in {} at the top level", library_ext()));
        }
        let mut used: u64 = 0;
        let (lib_i, lib_name) = mine.remove(0);
        s.orig_name = lib_name.clone();
        s.library = version.join(&lib_name);
        copy_out(&mut zr, lib_i, &s.library, lim.library, &mut used, lim.unpack)?;
        if !infos.is_empty() {
            let stem = lib_name.strip_suffix(ext_of(&lib_name)).unwrap_or(&lib_name).to_string();
            let mut chosen = infos[0].0;
            for (i, n) in &infos {
                if n.strip_suffix(".info").unwrap_or(n).to_lowercase() == stem.to_lowercase() {
                    chosen = *i;
                }
            }
            copy_out(&mut zr, chosen, &version.join(INFO_FILE), MAX_INFO_SIZE as u64, &mut used, lim.unpack)?;
            self.read_info(version, s)?;
        }
        for (i, name) in &keep {
            copy_out(&mut zr, *i, &version.join(name), lim.unpack, &mut used, lim.unpack)?;
            if name.to_lowercase().starts_with("assets/") {
                s.assets += 1;
            } else {
                s.system += 1;
            }
        }
        Ok(())
    }

    fn read_info(&self, version: &Path, s: &mut Staged) -> Result<()> {
        let f = File::open(version.join(INFO_FILE))?;
        s.info = Some(parse_info(f));
        s.has_info = true;
        Ok(())
    }
}

/// Unpacks one entry. What's counted is what really comes out, not what the header claims.
fn copy_out<R: Read + io::Seek>(
    zr: &mut zip::ZipArchive<R>,
    index: usize,
    to: &Path,
    limit: u64,
    used: &mut u64,
    unpack_limit: u64,
) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut f = zr.by_index(index).map_err(|e| Error(format!("this .zip can't be read: {e}")))?;
    let name = f.name().to_string();
    let mut out = create_new(to, 0o644)?;
    let copied = io::copy(&mut f.by_ref().take(limit.saturating_add(1)), &mut out).and_then(|n| out.flush().map(|_| n));
    drop(out);
    let n = copied.map_err(|e| Error(format!("{name:?} in this package can't be unpacked: {e}")))?;
    if n > limit {
        return err(format!("{name:?} unpacks to more than the {} MB allowed", limit >> 20));
    }
    *used += n;
    if *used > unpack_limit {
        return err(format!("this package unpacks to more than the {} MB allowed", unpack_limit >> 20));
    }
    Ok(())
}

/// Refuses a path in a package that climbs out, or means something else to Windows than it looks
/// like.
fn check_entry_name(name: &str) -> std::result::Result<(), &'static str> {
    if name.is_empty() || name.len() > 240 {
        return Err("is too long to use");
    }
    if name.contains('\\') || name.contains([':', '\0']) || !is_local(name) || name.starts_with('/') {
        return Err("climbs out of its folder");
    }
    let segs: Vec<&str> = name.split('/').collect();
    if segs.len() > 16 {
        return Err("is nested too deeply");
    }
    for seg in segs {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err("climbs out of its folder");
        }
        if seg.ends_with('.') || seg.ends_with(' ') || reserved_name(seg) {
            return Err("isn't a name that can be used");
        }
        if seg.chars().any(|r| (r as u32) < 0x20 || r as u32 == 0x7f) {
            return Err("isn't a name that can be used");
        }
    }
    Ok(())
}

// ---- from an address ----

const PUBLIC_ONLY: &str = "Only addresses on the public internet can be used, not this server or your local network.";

fn private_v4(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_multicast() || ip.is_unspecified()
}

fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => private_v4(v),
        IpAddr::V6(v) => private_v6(v),
    }
}

fn private_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return private_v4(v4);
    }
    ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_multicast() || ip.is_unspecified()
}

/// Refuses an address before anything connects. Which machine a name really leads to is checked by
/// the client when it connects, because that's the only moment the answer means anything; this
/// catches what never needs a lookup.
pub fn check_fetch_url(raw: &str) -> Result<Url> {
    let not_web = || Error("That isn't a web address.".into());
    let u = Url::parse(raw.trim()).map_err(|_| not_web())?;
    if u.host().is_none() || u.host_str() == Some("") {
        return Err(not_web());
    }
    if u.scheme() != "https" {
        return err("Only https addresses can be used, so the file can't be changed on its way here.");
    }
    if !u.username().is_empty() || u.password().is_some() {
        return err("A web address with a password in it can't be used.");
    }
    match u.host() {
        Some(Host::Domain(d)) => {
            let host = d.to_lowercase();
            let host = host.strip_suffix('.').unwrap_or(&host);
            if host.is_empty()
                || host == "localhost"
                || !host.contains('.') && !host.contains(':')
                || [".localhost", ".local", ".internal", ".lan", ".home", ".arpa"].iter().any(|s| host.ends_with(s))
            {
                return err(PUBLIC_ONLY);
            }
        }
        Some(Host::Ipv4(ip)) if private_ip(IpAddr::V4(ip)) => return err(PUBLIC_ONLY),
        Some(Host::Ipv6(ip)) if private_ip(IpAddr::V6(ip)) => return err(PUBLIC_ONLY),
        _ => {}
    }
    Ok(u)
}

/// Keeps what is useful of a client's error.
fn friendly_fetch_error(e: FetchError) -> Error {
    match e {
        FetchError::Refused(m) => Error(m),
        FetchError::Other(m) if m.contains("not on the internet") => Error(PUBLIC_ONLY.into()),
        FetchError::Other(m) => Error(format!("That address couldn't be reached: {m}")),
    }
}

/// Only ever a label and a hint at what the file is.
fn fetched_name(u: &Url) -> String {
    let path = u.path();
    let trimmed = path.trim_end_matches('/');
    let name = if trimmed.is_empty() { if path.is_empty() { "." } else { "/" } } else { trimmed.rsplit('/').next().unwrap_or(".") };
    // A name in a web address is percent-encoded; the plain file name is what is kept.
    let name = percent_decode(name);
    if check_file_name(&name).is_err() { "core".into() } else { name }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads a body, and says when it broke off.
struct Watched<'a> {
    r: Box<dyn Read + Send>,
    broke: &'a AtomicBool,
}

impl Read for Watched<'_> {
    fn read(&mut self, p: &mut [u8]) -> io::Result<usize> {
        self.r.read(p).inspect_err(|_| self.broke.store(true, Ordering::Relaxed))
    }
}

impl CustomStore {
    /// Downloads a core or zip. The client refuses private addresses when it connects, redirects
    /// stay on https and are re-checked, and the size is capped however much the far end says it
    /// will send.
    pub fn stage_url(&self, raw: &str) -> Result<Staged> {
        let Some(client) = &self.client else { return err("this server has no way to fetch an address") };
        let u = check_fetch_url(raw)?;
        let check = |to: &str, via: usize| -> std::result::Result<(), String> {
            if via >= 5 {
                return Err("The address redirected too many times.".into());
            }
            check_fetch_url(to).map(|_| ()).map_err(|e| format!("The address redirected somewhere that isn't allowed. {e}"))
        };
        let resp = client
            .get(&FetchRequest { url: u.as_str(), timeout: None, idle: Some(FETCH_IDLE), redirect: &check })
            .map_err(friendly_fetch_error)?;
        if resp.status != 200 {
            return err(format!("The server at that address answered {}.", status_line(resp.status)));
        }
        let max = self.limits().package;
        if resp.content_length.is_some_and(|n| n > max) {
            return Err(too_large(max));
        }
        let name = Url::parse(&resp.final_url).map(|f| fetched_name(&f)).unwrap_or_else(|_| fetched_name(&u));
        let broke = AtomicBool::new(false);
        let mut s = match self.begin(Watched { r: resp.body, broke: &broke }, &name) {
            Ok(s) => s,
            Err(_) if broke.load(Ordering::Relaxed) => return err("The download stopped arriving."),
            Err(e) => return Err(e),
        };
        s.source = "url".into();
        s.source_url = u.to_string();
        Ok(s)
    }
}

// ---- from a folder ----

/// A file someone put where cores go.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PlacedFile {
    /// What a request names it by: the folder's number, a slash, and the name.
    pub key: String,
    /// Its name.
    pub name: String,
    /// The folder it's in.
    pub folder: PathBuf,
    /// Our own cores folder; a copy is moved out of it once approved.
    pub ours: bool,
    /// Its size.
    pub size: u64,
    /// Why it can't be picked, such as being a link.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub refuse: String,
}

impl CustomStore {
    /// Lists candidate files. A request can only name a key from this list, so no request can name a
    /// path: there's nothing to climb out of.
    pub fn list_placed(&self) -> Vec<PlacedFile> {
        let mut out = Vec::new();
        for (i, dir) in self.placed.iter().enumerate() {
            let Ok(ents) = fs::read_dir(dir) else { continue };
            let mut ents: Vec<_> = ents.flatten().collect();
            ents.sort_by_key(|e| e.file_name());
            for e in ents {
                let name = e.file_name().to_string_lossy().into_owned();
                let ext = lower_ext(&name);
                if !is_library_ext(&ext) && ext != ".zip" {
                    continue;
                }
                if check_file_name(&name).is_err() {
                    continue;
                }
                let mut p = PlacedFile { key: format!("{i}/{name}"), name, folder: dir.clone(), ours: i == 0, ..PlacedFile::default() };
                if !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    p.refuse = "It's a link or a folder. Put the file itself here.".into();
                } else if let Ok(m) = e.metadata() {
                    p.size = m.len();
                    if p.size > self.limits().package {
                        p.refuse = too_large(self.limits().package).0;
                    }
                }
                out.push(p);
                if out.len() >= 2000 {
                    return out;
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Copies a listed file in. It's a copy, so a link could only ever have shown us its contents,
    /// and what was tested is what runs. It's refused anyway: a link out of the folder isn't
    /// something anyone should need.
    pub fn stage_placed(&self, key: &str) -> Result<Staged> {
        let Some(found) = self.list_placed().into_iter().find(|p| p.key == key) else {
            return err("That file isn't in the cores folder.");
        };
        if !found.refuse.is_empty() {
            return err(found.refuse);
        }
        let src = found.folder.join(&found.name);
        if !fs::symlink_metadata(&src)?.file_type().is_file() {
            return err("It's a link or a folder. Put the file itself here.");
        }
        let f = File::open(&src)?;
        let mut s = self.begin(f, &found.name)?;
        s.source = "placed".into();
        if found.ours {
            s.placed = src;
        }
        // A matching info file beside it comes along, as it would in a package.
        let stem = found.name.strip_suffix(ext_of(&found.name)).unwrap_or(&found.name);
        if !s.has_info
            && let Ok(b) = read_regular(&found.folder.join(format!("{stem}.info")), MAX_INFO_SIZE as u64)
        {
            let version = s.library.parent().unwrap_or(Path::new("")).to_path_buf();
            if fs::write(version.join(INFO_FILE), b).is_ok() {
                let _ = self.read_info(&version, &mut s);
            }
        }
        Ok(s)
    }
}

fn read_regular(p: &Path, limit: u64) -> Result<Vec<u8>> {
    let m = fs::symlink_metadata(p)?;
    if !m.file_type().is_file() || m.len() > limit {
        return err("not usable");
    }
    Ok(fs::read(p)?)
}

// ---- approved versions ----

/// Turns a file name into a core's name here. A name our own table uses gets a suffix: a custom
/// build isn't the core the table vouches for, and must never be mistaken for it or change which
/// core a console already uses.
pub fn suggest_id(file_name: &str, reported: &str) -> String {
    let mut id = clean_id(file_name.strip_suffix(ext_of(file_name)).unwrap_or(file_name));
    if id.is_empty() || id == "core" {
        let alt = clean_id(reported);
        if !alt.is_empty() {
            id = alt;
        }
    }
    if id.is_empty() {
        id = "custom-core".into();
    }
    avoid_table_id(&id)
}

/// Gives a name in our table a suffix.
pub fn avoid_table_id(id: &str) -> String {
    if consoles::core_license(id).is_some() && !consoles::is_non_commercial(id) {
        let suffixed = format!("{id}-custom");
        if suffixed.len() <= 64 {
            return suffixed;
        }
    }
    id.to_string()
}

fn clean_id(s: &str) -> String {
    let mut s = s.to_lowercase();
    for cut in ["_libretro", "-libretro", ".libretro"] {
        if let Some(t) = s.strip_suffix(cut) {
            s = t.to_string();
        }
    }
    let mut b = String::new();
    for r in s.chars() {
        if r.is_ascii_lowercase() || r.is_ascii_digit() || r == '_' || r == '-' {
            b.push(r);
        } else if !b.is_empty() && !b.ends_with('_') {
            b.push('_');
        }
    }
    let mut out = b.trim_matches(['_', '-']).to_string();
    if out.len() > 56 {
        out.truncate(56);
        out = out.trim_end_matches(['_', '-']).to_string();
    }
    if valid_id(&out) { out } else { String::new() }
}

/// Says whether a name can be a custom core's.
pub fn valid_custom_id(id: &str) -> bool {
    valid_id(id) && id != ".staging"
}

/// The state of a core file against what was approved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CoreFileState {
    /// `ok`, `changed`, `missing` or `link`.
    pub state: String,
    /// The hash it has now, when it changed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub found: String,
}

impl CustomStore {
    /// Where one approved version lives.
    pub fn version_folder(&self, id: &str, sum: &str) -> PathBuf {
        self.dir.join(id).join(sum.get(..12).unwrap_or(sum))
    }

    /// The file of one approved version.
    pub fn core_path(&self, id: &str, sum: &str) -> PathBuf {
        self.version_folder(id, sum).join(file_name(id))
    }

    /// A version's own folder of support files, or `None` when it has none.
    pub fn assets_path(&self, id: &str, sum: &str) -> Option<PathBuf> {
        let p = self.version_folder(id, sum).join("assets");
        fs::symlink_metadata(&p).ok().filter(|m| m.is_dir()).map(|_| p)
    }

    /// Makes a stage an approved version of a core. It re-reads the hash first: what gets approved
    /// has to be what was tested. It returns the system files it added to the BIOS folder, so
    /// removing the core can take back only those, and anything it left because the owner already
    /// has a file by that name.
    pub fn commit(&self, s: &Staged, id: &str) -> Result<(Vec<String>, Vec<String>)> {
        if !valid_custom_id(id) {
            return err("that name can't be used for a core");
        }
        let sum = hash_file(&s.library)?;
        if sum != s.sha256 {
            return err("the file changed after it was tested, so it can't be approved");
        }
        fs::create_dir_all(self.dir.join(id))?;
        let version = s.library.parent().unwrap_or(Path::new("")).to_path_buf();
        let (added, kept) = self.move_system(&version.join("system"))?;
        let dest = self.version_folder(id, &sum);
        if self.verify(id, &sum).state == "ok" {
            // The same file again, perhaps with a game running on it. Whatever came with this copy
            // joins what's already there, and the file itself stays put.
            let from = version.join("assets");
            if path_exists(&from) {
                merge_into(&from, &dest.join("assets"))?;
            }
            let from = version.join(INFO_FILE);
            if path_exists(&from) {
                fs::rename(&from, dest.join(INFO_FILE))?;
            }
        } else {
            fs::rename(&s.library, version.join(file_name(id)))?;
            remove_all(&dest).map_err(|e| Error(format!("an old copy of this version can't be replaced: {e}")))?;
            fs::rename(&version, &dest)?;
        }
        let _ = remove_all(&s.dir);
        // Under the module's sandbox chmod is refused, and a core is loaded, not run, so it does no
        // harm.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = fs::set_permissions(self.core_path(id, &sum), fs::Permissions::from_mode(0o755))
                && e.kind() != io::ErrorKind::PermissionDenied
            {
                return Err(e.into());
            }
        }
        if !s.placed.as_os_str().is_empty() {
            // It has moved to where approved cores live. Left behind, it would only look like
            // another core waiting to be added.
            let _ = fs::remove_file(&s.placed);
            let stem = s.placed.to_string_lossy();
            let stem = stem.strip_suffix(ext_of(&stem)).unwrap_or(&stem).to_string();
            let _ = fs::remove_file(format!("{stem}.info"));
        }
        Ok((added, kept))
    }

    /// Puts a package's `system/` files in the BIOS folder. A BIOS file is somebody's own, so
    /// nothing there is ever overwritten.
    fn move_system(&self, from: &Path) -> Result<(Vec<String>, Vec<String>)> {
        if fs::symlink_metadata(from).is_err() {
            return Ok((vec![], vec![]));
        }
        if self.system.as_os_str().is_empty() {
            return err("there is no BIOS folder to put these files in");
        }
        let (mut added, mut kept) = (Vec::new(), Vec::new());
        walk_files(from, Path::new(""), &mut |path, rel| {
            let rels = rel.to_string_lossy().replace('\\', "/");
            if !is_local(&rels) {
                return err("a file tried to leave the BIOS folder");
            }
            let to = self.system.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::symlink_metadata(&to).is_ok() {
                kept.push(rels);
                return Ok(());
            }
            fs::rename(path, &to)?;
            added.push(rels);
            Ok(())
        })?;
        Ok((added, kept))
    }

    /// Adds an info file or a package's `assets/` and `system/` folders to a version already
    /// approved. The core file itself can't change this way.
    pub fn add_extras<R: Read>(&self, mut r: R, name: &str, id: &str, sum: &str) -> Result<(Vec<String>, Vec<String>)> {
        check_file_name(name)?;
        let version = self.version_folder(id, sum);
        match lower_ext(name).as_str() {
            ".info" => {
                let mut b = Vec::new();
                (&mut r).take(MAX_INFO_SIZE as u64 + 1).read_to_end(&mut b)?;
                if b.len() > MAX_INFO_SIZE {
                    return err("this is too long to be a core's info file");
                }
                write_file(&version.join(INFO_FILE), &b, 0o644)?;
                return Ok((vec![], vec![]));
            }
            ".zip" => {}
            _ => return err("add a core's .info file, or a .zip holding assets/ or system/ folders"),
        }
        let (_, dir) = self.new_stage()?;
        let result = self.add_zip(&mut r, &dir, &version);
        let _ = remove_all(&dir);
        result
    }

    fn add_zip<R: Read>(&self, r: &mut R, dir: &Path, version: &Path) -> Result<(Vec<String>, Vec<String>)> {
        let incoming = dir.join("incoming");
        let mut f = create_new(&incoming, 0o600)?;
        let lim = self.limits();
        let n = io::copy(&mut r.take(lim.package + 1), &mut f)?;
        f.flush()?;
        drop(f);
        if n > lim.package {
            return Err(too_large(lim.package));
        }
        let cant_read = |e: &dyn std::fmt::Display| Error(format!("this .zip can't be read: {e}"));
        let mut zr = zip::ZipArchive::new(File::open(&incoming)?).map_err(|e| cant_read(&e))?;
        if zr.len() > lim.entries {
            return err(format!("this package holds more than {} files", lim.entries));
        }
        let unpacked = dir.join("v");
        let mut used: u64 = 0;
        let mut files = 0;
        for i in 0..zr.len() {
            let (name, regular) = {
                let f = zr.by_index_raw(i).map_err(|e| cant_read(&e))?;
                (f.name().to_string(), f.unix_mode().is_none_or(|m| matches!(m & 0o170000, 0 | 0o100000)))
            };
            let clean = name.strip_suffix('/').unwrap_or(&name).to_string();
            if let Err(e) = check_entry_name(&clean) {
                return err(format!("this package has a file called {name:?}, which {e}"));
            }
            if name.ends_with('/') {
                continue;
            }
            if !regular {
                return err(format!("this package has a link or special file ({name:?}), which isn't allowed"));
            }
            let lower = clean.to_lowercase();
            if !lower.starts_with("assets/") && !lower.starts_with("system/") {
                continue;
            }
            let to = unpacked.join(&clean);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut zf = zr.by_index(i).map_err(|e| cant_read(&e))?;
            let mut out = create_new(&to, 0o644)?;
            let written = io::copy(&mut zf.by_ref().take(lim.unpack - used + 1), &mut out).and_then(|n| out.flush().map(|_| n))?;
            used += written;
            if used > lim.unpack {
                return err(format!("this package unpacks to more than the {} MB allowed", lim.unpack >> 20));
            }
            files += 1;
        }
        if files == 0 {
            return err("this package holds nothing to add: it needs an assets/ or system/ folder");
        }
        let (added, kept) = self.move_system(&unpacked.join("system"))?;
        let from = unpacked.join("assets");
        if path_exists(&from) {
            merge_into(&from, &version.join("assets"))?;
        }
        Ok((added, kept))
    }

    /// Reads a version's info file, if it has one.
    pub fn read_version_info(&self, id: &str, sum: &str) -> Option<Info> {
        let b = read_regular(&self.version_folder(id, sum).join(INFO_FILE), MAX_INFO_SIZE as u64).ok()?;
        Some(parse_info(b.as_slice()))
    }

    /// Reads the whole file and compares it. It can't be a link: everything in this folder got here
    /// by being written by us.
    pub fn verify(&self, id: &str, sum: &str) -> CoreFileState {
        let p = self.core_path(id, sum);
        let state = |s: &str, found: &str| CoreFileState { state: s.into(), found: found.into() };
        let Ok(m) = fs::symlink_metadata(&p) else { return state("missing", "") };
        if !m.file_type().is_file() {
            return state("link", "");
        }
        let Ok(got) = hash_file(&p) else { return state("missing", "") };
        if got != sum { state("changed", &got) } else { state("ok", "") }
    }

    /// Deletes one kept version. A file in use on Windows simply stays until next time.
    pub fn remove_version(&self, id: &str, sum: &str) {
        let _ = remove_all(&self.version_folder(id, sum));
    }

    /// Deletes everything of a core, and only the files it added to the BIOS folder. Saves live
    /// elsewhere and are never touched.
    pub fn remove_core(&self, id: &str, system_files: &[String]) -> Result<()> {
        if !valid_custom_id(id) {
            return err("bad core name");
        }
        for rel in system_files {
            if is_local(rel) && !self.system.as_os_str().is_empty() {
                let _ = fs::remove_file(self.system.join(rel));
            }
        }
        remove_all(&self.dir.join(id))?;
        Ok(())
    }
}

/// Calls `f` with the path and the path below `root` of every file under it, folders in name
/// order and without following links. Anything that isn't a plain file is an error.
fn walk_files(dir: &Path, rel: &Path, f: &mut dyn FnMut(&Path, &Path) -> Result<()>) -> Result<()> {
    let mut ents: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        let t = e.file_type()?;
        let (path, below) = (e.path(), rel.join(e.file_name()));
        if t.is_dir() {
            walk_files(&path, &below, f)?;
        } else if t.is_file() {
            f(&path, &below)?;
        } else {
            return err("a link or special file appeared while unpacking");
        }
    }
    Ok(())
}

/// Moves one folder's files into another, replacing files of the same name.
fn merge_into(from: &Path, to: &Path) -> Result<()> {
    walk_files(from, Path::new(""), &mut |path, rel| {
        if !is_local(&rel.to_string_lossy().replace('\\', "/")) {
            return err("a file tried to leave its folder");
        }
        let dest = to.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(path, dest)?;
        Ok(())
    })
}

#[cfg(test)]
mod tests;
