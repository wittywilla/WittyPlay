// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Installs emulators under `<data dir>/emulators`: downloads one from the list, checks its hash
//! before anything is unpacked, unpacks it into a staging folder, and moves that into place in one
//! step.
//!
//! The download itself is done by a [`Fetcher`] the caller gives, so this crate holds no HTTP
//! client: the module plugs in its own, which goes through the host's egress proxy (see
//! [`proxy_from_env`]).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalog::{
    Artifact, DEFAULT_HOSTS, Emulator, VALID_ID, VALID_VERSION, check_url, clean_url_error, default_hosts, go_arch, go_os, safe_url,
};
use crate::error::{Error, Result};
use crate::manual::{SOURCE_MANUAL, now};
use crate::unpack::unpack;
use crate::util::{rand_hex, write_atomic};

/// One gibibyte downloaded, at most, unless the installer says otherwise. An emulator's AppImage
/// is a few hundred megabytes at most; anything far past that is a mistake or an attack.
pub const DEFAULT_MAX_DOWNLOAD: i64 = 1 << 30;
/// Four gibibytes unpacked, at most.
pub const DEFAULT_MAX_UNPACKED: i64 = 4 << 30;

/// Redirects one download may follow.
pub const MAX_REDIRECTS: usize = 5;

/// An emulator on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    /// Its id.
    #[serde(default)]
    pub id: String,
    /// Its version.
    #[serde(default)]
    pub version: String,
    /// `<data dir>/emulators/<id>/<version>`.
    #[serde(default)]
    pub dir: PathBuf,
    /// The program, relative to `dir`.
    #[serde(default)]
    pub entry: String,
    /// The hash of what was installed.
    #[serde(default)]
    pub sha256: String,
    /// Where it came from: the address, `manual` or `own`.
    #[serde(default)]
    pub source: String,
    /// When, in Unix seconds.
    #[serde(default, rename = "installedAt")]
    pub installed_at: i64,
    /// It was installed with placeholders allowed, and its hash was only recorded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unverified: bool,
}

/// How far an install has got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// One of the `PHASE_` words.
    pub phase: &'static str,
    /// Bytes so far.
    pub got: i64,
    /// Bytes in all; -1 when not known.
    pub total: i64,
    /// How much of the download was kept from an earlier try.
    pub resumed: i64,
}

/// Phases of an install.
pub const PHASE_DOWNLOADING: &str = "downloading";
/// Checking the hash.
pub const PHASE_VERIFYING: &str = "verifying";
/// Unpacking.
pub const PHASE_UNPACKING: &str = "unpacking";
/// Finished.
pub const PHASE_DONE: &str = "done";

/// Stops an install from another thread.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A token nobody has cancelled.
    pub fn new() -> Self {
        Self::default()
    }
    /// Cancels: the install stops at its next chunk.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    /// Says whether it was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// What a [`Fetcher`] is asked for: one GET of an address, from byte `range_from` on when set.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// The address. It has passed [`check_url`].
    pub url: String,
    /// Ask for the file from this byte on (a `Range: bytes=N-` request).
    pub range_from: Option<u64>,
    /// The hosts a redirect may lead to. The fetcher must call [`check_redirect`] with each
    /// redirect's address and the number of requests already made, and give up on its error.
    pub hosts: Vec<String>,
    /// The whole download may take this long.
    pub timeout: Duration,
}

/// The answer to a [`FetchRequest`].
pub struct FetchResponse {
    /// The status code.
    pub status: u16,
    /// The status's words, such as `Partial Content`.
    pub reason: String,
    /// The body's length when the server says.
    pub content_length: Option<u64>,
    /// The `Content-Range` header.
    pub content_range: Option<String>,
    /// The address the body finally came from, after any redirect. Checked against the host list.
    pub final_url: String,
    /// The body.
    pub body: Box<dyn Read + Send>,
}

/// Fetches bytes from an address. The module gives its own client (through the host's egress
/// proxy); tests give fixtures. An error must never repeat an address's login or query: they're
/// taken out of the text on the way up, but a fetcher that never puts them in is better.
pub trait Fetcher: Send + Sync {
    /// Does one GET.
    fn get(&self, req: &FetchRequest) -> Result<FetchResponse>;
}

/// A fetcher that fetches nothing: for an installer that only registers what's already there.
#[derive(Debug, Default)]
pub struct NoFetch;

impl Fetcher for NoFetch {
    fn get(&self, _: &FetchRequest) -> Result<FetchResponse> {
        Err(Error::msg("this installer has no way to download"))
    }
}

/// What a fetcher does with each redirect: refuses too many, and any address that isn't on the
/// list. `previous` is how many requests were made before this one.
pub fn check_redirect(url: &str, hosts: &[String], previous: usize) -> Result<()> {
    if previous > MAX_REDIRECTS {
        return Err(Error::msg("the download redirected too many times"));
    }
    check_url(url, hosts).map_err(|e| Error::msg(format!("the download tried to go somewhere else: {e}")))
}

/// The proxy the host's egress rules name, from `HTTPS_PROXY` or `HTTP_PROXY` (either case), for
/// a [`Fetcher`] to use. `None` when neither is set.
pub fn proxy_from_env() -> Option<String> {
    ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

/// Hears how far an install has got, with the emulator's id.
pub type ProgressFn = Box<dyn Fn(&str, &Progress) + Send + Sync>;
/// Says where emulators run, as `(goos, goarch)`; empty strings mean "this machine".
pub type PlatformFn = Box<dyn Fn() -> (String, String) + Send + Sync>;

/// Installs emulators under `data_dir/emulators`.
pub struct Installer {
    /// The module's data folder.
    pub data_dir: PathBuf,
    /// Does the downloading.
    pub fetcher: Arc<dyn Fetcher>,
    /// Where downloads may come from; the built-in list when `None`.
    pub hosts: Option<Vec<String>>,
    /// Installs an entry whose hash says TODO, recording what it got. For developers checking a
    /// new entry, never for a server people use.
    pub allow_placeholders: bool,
    /// Hears how far an install has got. Called from the installing thread.
    pub on_progress: Option<ProgressFn>,
    /// The most to download; [`DEFAULT_MAX_DOWNLOAD`] when 0.
    pub max_download: i64,
    /// The most to unpack; [`DEFAULT_MAX_UNPACKED`] when 0.
    pub max_unpacked: i64,
    /// The system emulators run on, when it isn't this one's; this machine's when empty.
    pub goos: String,
    /// The processor emulators run on; this machine's when empty.
    pub goarch: String,
    /// Says where emulators run, which isn't always where this program does: a Docker daemon in a
    /// virtual machine runs Linux programs whatever the server's own system is. It's asked at
    /// each install.
    pub platform: Option<PlatformFn>,
    state: Mutex<()>,
    busy: Mutex<HashSet<String>>,
}

impl std::fmt::Debug for Installer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installer").field("data_dir", &self.data_dir).finish_non_exhaustive()
    }
}

impl Installer {
    /// An installer that can only register what an administrator already has on disk.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self::with_fetcher(data_dir, Arc::new(NoFetch))
    }

    /// An installer that downloads through `fetcher`.
    pub fn with_fetcher(data_dir: impl Into<PathBuf>, fetcher: Arc<dyn Fetcher>) -> Self {
        Installer {
            data_dir: data_dir.into(),
            fetcher,
            hosts: None,
            allow_placeholders: false,
            on_progress: None,
            max_download: 0,
            max_unpacked: 0,
            goos: String::new(),
            goarch: String::new(),
            platform: None,
            state: Mutex::new(()),
            busy: Mutex::new(HashSet::new()),
        }
    }

    /// The folder everything goes in.
    pub fn root(&self) -> PathBuf {
        self.data_dir.join("emulators")
    }

    fn state_path(&self) -> PathBuf {
        self.root().join("installed.json")
    }

    fn hosts(&self) -> Vec<String> {
        self.hosts.clone().unwrap_or_else(default_hosts)
    }

    fn platform(&self) -> (String, String) {
        if let Some(p) = &self.platform {
            let (os, arch) = p();
            if !os.is_empty() && !arch.is_empty() {
                return (os, arch);
            }
        }
        let os = if self.goos.is_empty() { go_os().to_string() } else { self.goos.clone() };
        let arch = if self.goarch.is_empty() { go_arch().to_string() } else { self.goarch.clone() };
        (os, arch)
    }

    /// The download of `e` for where emulators run, or `None`.
    pub fn artifact<'a>(&self, e: &'a Emulator) -> Option<&'a Artifact> {
        let (os, arch) = self.platform();
        e.for_platform(&os, &arch)
    }

    pub(crate) fn lock_state(&self) -> MutexGuard<'_, ()> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Returns what's installed, by id.
    pub fn list(&self) -> Result<Vec<Installed>> {
        let _g = self.lock_state();
        Ok(self.read_state()?.into_values().collect())
    }

    /// Returns one installed emulator, or `None`.
    pub fn get(&self, id: &str) -> Option<Installed> {
        self.list().ok()?.into_iter().find(|v| v.id == id)
    }

    pub(crate) fn read_state(&self) -> Result<BTreeMap<String, Installed>> {
        match fs::read(self.state_path()) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| Error::msg(format!("the list of installed emulators is unreadable: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub(crate) fn write_state(&self, st: &BTreeMap<String, Installed>) -> Result<()> {
        let b = serde_json::to_vec_pretty(st).map_err(|e| Error::msg(e.to_string()))?;
        write_atomic(&self.state_path(), &b, 0o644)
    }

    fn claim(&self, id: &str) -> bool {
        self.busy.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string())
    }

    fn release(&self, id: &str) {
        self.busy.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    fn progress(&self, id: &str, p: Progress) {
        if let Some(f) = &self.on_progress {
            f(id, &p);
        }
    }

    /// Downloads one emulator from the list, checks its hash before anything is unpacked, unpacks
    /// it into a staging folder, and moves that into place in one step. Blocks until it's done:
    /// call it from a worker thread.
    pub fn install(&self, cancel: &Cancel, e: &Emulator) -> Result<Installed> {
        if e.manual.is_some() {
            return Err(Error::Manual);
        }
        if !VALID_ID.is_match(&e.id) || !VALID_VERSION.is_match(&e.version) {
            return Err(Error::msg("that emulator's name or version can't be a folder name"));
        }
        if e.non_commercial {
            return Err(Error::NonCommercial);
        }
        let (goos, goarch) = self.platform();
        let art = e.for_platform(&goos, &goarch).ok_or(Error::NoArtifact)?;
        if art.placeholder() && !self.allow_placeholders {
            return Err(Error::Placeholder);
        }
        check_url(&art.url, &self.hosts())?;
        if !self.claim(&e.id) {
            return Err(Error::Busy);
        }
        let res = self.install_claimed(cancel, e, art);
        self.release(&e.id);
        res
    }

    fn install_claimed(&self, cancel: &Cancel, e: &Emulator, art: &Artifact) -> Result<Installed> {
        let dir = self.root().join(&e.id);
        fs::create_dir_all(&dir)?;
        let stage = tempfile::Builder::new().prefix(".staging-").tempdir_in(&dir)?;

        // The download is kept beside the staging folder under a name made from the hash it must
        // have, so that a try that was cut short is carried on from, and a part of some other
        // version's file never is. A file nobody has hashed has no such name and always starts
        // again.
        let mut file = stage.path().join("download");
        let keep = !art.placeholder();
        if keep {
            file = dir.join(format!(".partial-{}", &art.sha256[..16]));
            let own_name = file.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let stage_name = stage.path().file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            clear_partials(&dir, &[own_name, stage_name]);
        }
        let (sum, size) = self.fetch(cancel, &e.id, &art.url, &file, art.size)?;
        if !art.placeholder() && sum != art.sha256 {
            let _ = fs::remove_file(&file); // nothing of it can be trusted, so nothing of it is kept
            return Err(Error::Hash { expected: art.sha256.clone(), got: sum });
        }
        let _cleanup = Remove(if keep { Some(file.clone()) } else { None });
        self.progress(&e.id, Progress { phase: PHASE_UNPACKING, got: size, total: size, resumed: 0 });
        let tree = stage.path().join("tree");
        fs::create_dir(&tree)?;
        let limit = if self.max_unpacked <= 0 { DEFAULT_MAX_UNPACKED } else { self.max_unpacked };
        unpack(&art.archive, &file, size, &tree, &art.entry, limit)
            .map_err(|source| Error::Unpack { name: e.name.clone(), source: Box::new(source) })?;
        mark_entry(&tree, &art.entry)?;

        let final_dir = dir.join(&e.version);
        let mut old: Option<PathBuf> = None;
        if fs::symlink_metadata(&final_dir).is_ok() {
            let o = dir.join(format!(".old-{}", rand_hex()));
            fs::rename(&final_dir, &o)?;
            old = Some(o);
        }
        if let Err(err) = fs::rename(&tree, &final_dir) {
            if let Some(o) = &old {
                let _ = fs::rename(o, &final_dir);
            }
            return Err(err.into());
        }
        if let Some(o) = old {
            let _ = fs::remove_dir_all(o);
        }

        let rec = Installed {
            id: e.id.clone(),
            version: e.version.clone(),
            dir: final_dir.clone(),
            entry: art.entry.replace('\\', "/"),
            sha256: sum,
            source: art.url.clone(),
            installed_at: now(),
            unverified: art.placeholder(),
        };
        let _g = self.lock_state();
        let mut st = self.read_state()?;
        if let Some(prev) = st.get(&e.id)
            && prev.dir != final_dir
        {
            let _ = fs::remove_dir_all(&prev.dir); // another version: one at a time
        }
        st.insert(e.id.clone(), rec.clone());
        self.write_state(&st)?;
        Ok(rec)
    }

    /// Removes an emulator and everything under its folder. Saves and settings aren't there:
    /// they're in each person's own folder.
    pub fn uninstall(&self, id: &str) -> Result<()> {
        if !VALID_ID.is_match(id) {
            return Err(Error::msg("bad emulator name"));
        }
        if !self.claim(id) {
            return Err(Error::Busy);
        }
        let res = (|| {
            let _g = self.lock_state();
            let mut st = self.read_state()?;
            let rec = st.get(id).ok_or(Error::NotInstalled)?;
            // An emulator the administrator installed themselves is only forgotten: its files are
            // theirs, wherever they put it.
            if rec.source != SOURCE_MANUAL {
                match fs::remove_dir_all(self.root().join(id)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
            st.remove(id);
            self.write_state(&st)
        })();
        self.release(id);
        res
    }

    /// Brings one file to disk at `to` and returns its SHA-256 in hex and its size. It carries on
    /// from what an earlier try left there when the server allows (a Range request), and starts
    /// again when it doesn't. Whatever it carried on from, the hash is taken over the whole file
    /// as it is on disk at the end, so a part that was tampered with between tries is caught like
    /// any other bad download. It refuses more than the cap, and anything that isn't `want` bytes
    /// when `want` is known.
    fn fetch(&self, cancel: &Cancel, id: &str, url: &str, to: &Path, want: i64) -> Result<(String, i64)> {
        let hosts = self.hosts();
        let limit = if self.max_download <= 0 { DEFAULT_MAX_DOWNLOAD } else { self.max_download };
        if want > limit {
            return Err(Error::TooLarge);
        }
        let mut have: i64 = 0;
        if let Ok(st) = fs::symlink_metadata(to) {
            if !st.is_file() || st.len() as i64 > limit || (want > 0 && st.len() as i64 > want) {
                fs::remove_file(to)?;
            } else {
                have = st.len() as i64;
            }
        }
        if want > 0 && have == want {
            // All of it is here from last time: only the hash is left to check.
            return Ok((hash_file(to)?, have));
        }
        let mut req = FetchRequest { url: url.to_string(), range_from: None, hosts, timeout: Duration::from_secs(30 * 60) };
        if have > 0 && (want <= 0 || have < want) {
            req.range_from = Some(have as u64);
        }
        let resp = self.fetcher.get(&req).map_err(|e| match e {
            Error::Msg(m) => Error::Msg(clean_url_error(&m, url)),
            other => other,
        })?;
        check_url(&resp.final_url, &req.hosts).map_err(|e| Error::msg(format!("the download tried to go somewhere else: {e}")))?;
        let mut append = false;
        let range_ok = resp.content_range.as_deref().is_some_and(|r| r.starts_with(&format!("bytes {have}-")));
        if resp.status == 206 && have > 0 && range_ok {
            append = true;
        } else if resp.status == 200 {
            have = 0;
        } else if resp.status == 416 && have > 0 {
            // What's here is no part of what the server has now: start again next time.
            let _ = fs::remove_file(to);
            return Err(Error::msg("the download changed since it was started; try again"));
        } else {
            return Err(Error::msg(format!("the download server answered {} {}", resp.status, resp.reason)));
        }
        let mut total: i64 = -1;
        if let Some(cl) = resp.content_length {
            total = have + cl as i64;
        }
        if total > limit || (want > 0 && total >= 0 && total != want) {
            return Err(Error::TooLarge);
        }
        if want > 0 {
            total = want;
        }
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true);
        if append {
            opts.append(true);
        } else {
            opts.truncate(true);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(to)?;
        self.progress(id, Progress { phase: PHASE_DOWNLOADING, got: have, total, resumed: have });
        // Copies at most limit-have+1 bytes, so that one over the cap is seen.
        let mut body = resp.body.take((limit - have + 1).max(0) as u64);
        let mut buf = vec![0u8; 64 * 1024];
        let mut got = have;
        let mut last_report = have;
        let mut n_total: i64 = 0;
        let copy: Result<()> = loop {
            if cancel.is_cancelled() {
                break Err(Error::Cancelled);
            }
            match body.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    if let Err(e) = f.write_all(&buf[..n]) {
                        break Err(e.into());
                    }
                    got += n as i64;
                    n_total += n as i64;
                    if got - last_report >= 1 << 20 {
                        last_report = got;
                        self.progress(id, Progress { phase: PHASE_DOWNLOADING, got, total, resumed: have });
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => break Err(e.into()),
            }
        };
        let closed = f.sync_all();
        if let Err(e) = copy {
            self.progress(id, Progress { phase: PHASE_DOWNLOADING, got, total, resumed: have });
            return Err(e); // what arrived stays, for the next try to carry on from
        }
        closed?;
        let size = have + n_total;
        if size > limit || (want > 0 && size > want) {
            let _ = fs::remove_file(to);
            return Err(Error::TooLarge);
        }
        if want > 0 && size < want {
            return Err(Error::msg("the download ended early; try again and it carries on from here"));
        }
        self.progress(id, Progress { phase: PHASE_VERIFYING, got: size, total: size, resumed: have });
        Ok((hash_file(to)?, size))
    }
}

/// Removes a file when dropped.
struct Remove(Option<PathBuf>);
impl Drop for Remove {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

/// Removes downloads and staging folders left from other versions and other tries.
fn clear_partials(dir: &Path, keep: &[String]) {
    let Ok(list) = fs::read_dir(dir) else { return };
    for d in list.flatten() {
        let n = d.file_name().to_string_lossy().into_owned();
        if !keep.contains(&n) && (n.starts_with(".partial-") || n.starts_with(".staging-") || n.starts_with(".old-")) {
            let p = d.path();
            if fs::remove_dir_all(&p).is_err() {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

fn hash_file(name: &Path) -> Result<String> {
    let mut f = fs::File::open(name)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Checks the program is there, a plain file, and executable. Its mode was given as it was made,
/// so nothing here changes it.
fn mark_entry(dir: &Path, entry: &str) -> Result<()> {
    let p = entry.split('/').fold(dir.to_path_buf(), |p, part| p.join(part));
    let st = fs::symlink_metadata(&p).map_err(|_| Error::msg(format!("the download doesn't hold the program {entry:?}")))?;
    if !st.is_file() {
        return Err(Error::msg(format!("the program {entry:?} isn't a plain file")));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if st.permissions().mode() & 0o100 == 0 {
            return Err(Error::msg(format!("the program {entry:?} isn't executable")));
        }
    }
    Ok(())
}

/// The hosts a default installer takes downloads from.
pub fn default_host_list() -> &'static [&'static str] {
    &DEFAULT_HOSTS
}

/// Shows an address as it may be logged.
pub fn loggable(url: &str) -> String {
    safe_url(url)
}
