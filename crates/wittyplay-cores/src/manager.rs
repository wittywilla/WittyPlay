// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Finds libretro cores on this machine and installs them on an administrator's request. A core is
//! someone else's native code, so downloads are held to one host, one list of names and one file.
//!
//! Under module API 7 a core is downloaded into the module's data folder, compared with the build
//! the release pinned in `native.json`, and then handed to the host (`POST /v1/native/verify`),
//! which moves it into the only folder that may run code. [`Manager::dir`] is that folder.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wittyplay_core::consoles::{self, CONSOLES, Console};
use wittyplay_core::pins::Pins;
use wittyplay_core::traits::traits;

use crate::builds::Builds;
use crate::fetch::{Fetch, FetchError, FetchRequest, NativeVerify, status_line};
use crate::util::{Error, Result, err, file_name, hex, library_ext, valid_id, write_file};

/// A core file on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Core {
    /// Its name, the file's name without `_libretro` and its extension.
    pub id: String,
    /// What people call it.
    pub name: String,
    /// Its licence; "" when we don't know this core.
    pub license: String,
    /// Where the file is.
    #[serde(skip)]
    pub path: PathBuf,
    /// `installed` or `custom`.
    pub source: String,
    /// The hash of the file as installed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    /// When it was installed, in Unix seconds.
    #[serde(rename = "installedAt", default, skip_serializing_if = "is_zero")]
    pub installed: i64,
    /// Its licence forbids commercial use.
    #[serde(rename = "nonCommercial", default, skip_serializing_if = "std::ops::Not::not")]
    pub non_commercial: bool,
    /// For custom cores: its version.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// For custom cores: the consoles it plays.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consoles: Vec<String>,
    /// For custom cores: where its licence came from, `info`, `table` or `admin`.
    #[serde(rename = "licenseSource", default, skip_serializing_if = "String::is_empty")]
    pub license_source: String,
    /// For custom cores: its folder of support files.
    #[serde(skip)]
    pub assets: PathBuf,
    /// A custom core that reported needing a graphics card.
    #[serde(skip)]
    pub wants_gpu: bool,
    /// A file someone placed that our table doesn't know and nobody has added: it stays listed so
    /// it can be, and nothing runs it until then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unapproved: bool,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// What lists the approved custom cores, when they are switched on.
pub type CustomList = Box<dyn Fn() -> Vec<Core> + Send + Sync>;

/// Looks in one folder it owns, and only for the cores the release lists.
pub struct Manager {
    /// Cores the host has verified are here; it is `WITTY_NATIVE`. Empty where the host gave none, and
    /// then there are no cores.
    pub dir: PathBuf,
    /// The module's data folder, where downloads wait for the host and install records are kept.
    /// `dir` when not set.
    pub data: Option<PathBuf>,
    /// A core's support files go here, in the folder cores are told is theirs.
    pub system: Option<PathBuf>,
    /// Lists the approved custom cores, when they are switched on.
    pub custom: Option<CustomList>,
    /// The package's own copies of the cores' support files, `<name>.zip`. Where there is none, a
    /// support file is downloaded.
    pub packaged: Option<PathBuf>,
    /// Reaches the download server. Without it nothing can be installed.
    pub fetch: Option<Arc<dyn Fetch>>,
    /// Hands a downloaded core to the host. Without it nothing can be installed.
    pub native: Option<Arc<dyn NativeVerify>>,
    /// The builds the release pins; a core not listed here is refused.
    pub builds: Builds,
    /// The files that may run, with their hashes (`native.json`).
    pub pins: Pins,
}

impl Manager {
    /// A manager reading and installing cores in `dir`, with the pinned builds this crate was
    /// built with and no way yet to download.
    pub fn new(dir: impl Into<PathBuf>) -> Manager {
        Manager {
            dir: dir.into(),
            data: None,
            system: None,
            custom: None,
            packaged: None,
            fetch: None,
            native: None,
            builds: Builds::embedded(),
            pins: Pins::embedded(),
        }
    }

    fn data_dir(&self) -> &Path {
        self.data.as_deref().unwrap_or(&self.dir)
    }
}

/// What an install ends with when the source sent another file than the one this release lists. The build server puts a
/// new build of every core under the same address, so this comes to every pin in time.
pub const CHANGED_AT_SOURCE: &str =
    "It changed at its source, and the new version hasn't been checked yet. Try again after the next update of WittyPlay.";

/// The folder in the module's data where downloads can be put by hand, under the names they have at the source: for a
/// server with no internet, and for the very builds a release lists once the source has newer ones.
pub const DOWNLOADED: &str = "downloaded";

const DOWNLOAD_HOST: &str = "buildbot.libretro.com";
const MAX_DOWNLOAD: u64 = 256 << 20;
/// How long a core download may take.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);

impl Manager {
    /// Returns the cores here: custom ones, and the ones the release lists.
    pub fn list(&self) -> Vec<Core> {
        let mut seen: Vec<String> = Vec::new();
        let mut out: Vec<Core> = Vec::new();
        if let Some(custom) = &self.custom {
            for c in custom() {
                seen.push(c.id.clone());
                out.push(c);
            }
        }
        let ents = (!self.dir.as_os_str().is_empty()).then(|| fs::read_dir(&self.dir).ok()).flatten();
        let mut names: Vec<(String, bool)> = ents
            .into_iter()
            .flat_map(|e| e.flatten())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_file()).unwrap_or(false)))
            .collect();
        names.sort();
        for (name, is_file) in names {
            let Some(id) = name.strip_suffix(&format!("_libretro{}", library_ext())) else { continue };
            if !is_file || !valid_id(id) || self.pins.library(&name).is_none() || seen.iter().any(|s| s == id) {
                continue;
            }
            seen.push(id.to_string());
            let mut c = Core {
                id: id.into(),
                name: id.into(),
                path: self.dir.join(&name),
                source: "installed".into(),
                non_commercial: consoles::is_non_commercial(id),
                ..Core::default()
            };
            if let Some(known) = consoles::core_license(id) {
                c.name = known.name;
                c.license = known.license;
            }
            c.unapproved = !offered(id);
            (c.sha256, c.installed) = self.record(id);
            out.push(c);
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Returns a core by name.
    pub fn find(&self, id: &str) -> Option<Core> {
        self.list().into_iter().find(|c| c.id == id)
    }

    /// Picks the core to play a console with: the one asked for if it's here, else the first in the
    /// console's list that is.
    pub fn for_console(&self, c: &Console, preferred: &str) -> Option<Core> {
        let all = self.list();
        let find = |id: &str| all.iter().find(|x| x.id == id).cloned();
        if !preferred.is_empty()
            && let Some(got) = find(preferred)
        {
            return Some(got);
        }
        c.cores.iter().find_map(|want| find(&want.id))
    }

    /// Every core here that can play a console, the one asked for first.
    pub fn all_for_console(&self, c: &Console, preferred: &str) -> Vec<Core> {
        let all = self.list();
        let mut out: Vec<Core> = Vec::new();
        let mut add = |id: &str| {
            if out.iter().any(|got| got.id == id) {
                return;
            }
            out.extend(all.iter().filter(|x| x.id == id).cloned());
        };
        if !preferred.is_empty() {
            add(preferred);
        }
        for want in &c.cores {
            add(&want.id);
        }
        out
    }

    /// [`Manager::for_console`] for a game about to start: a core that would refuse to run for want
    /// of a BIOS gives way to the next one that can. It also returns the core wanted, when nothing
    /// can run, so the message can say what's missing. The answer is `(core to play, core blocked)`.
    pub fn playable(&self, c: &Console, preferred: &str, system_dir: &Path) -> (Option<Core>, Option<Core>) {
        let all = self.list();
        let find = |id: &str| all.iter().find(|x| x.id == id).cloned();
        if !preferred.is_empty()
            && let Some(got) = find(preferred)
        {
            if !wittyplay_core::bios::missing_bios(&got.id, system_dir).is_empty() {
                return (None, Some(got));
            }
            return (Some(got), None);
        }
        let mut blocked = None;
        for want in &c.cores {
            let Some(got) = find(&want.id) else { continue };
            if wittyplay_core::bios::missing_bios(&got.id, system_dir).is_empty() {
                return (Some(got), None);
            }
            if blocked.is_none() {
                blocked = Some(got);
            }
        }
        (None, blocked)
    }
}

/// Says whether this platform has prebuilt cores to download.
pub fn can_download() -> bool {
    platform_path().is_some()
}

fn platform_path() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows/x86_64",
        ("linux", "x86_64") => "linux/x86_64",
        ("linux", "aarch64") => "linux/aarch64",
        ("linux", "arm") => "linux/armv7-neon-hf",
        ("macos", "x86_64") => "apple/osx/x86_64",
        ("macos", "aarch64") => "apple/osx/arm64",
        _ => return None,
    })
}

/// Says whether a core is on our download list. The list only holds cores whose licences allow it
/// (the console table).
pub fn offered(id: &str) -> bool {
    CONSOLES.iter().any(|c| c.cores.iter().any(|core| core.id == id))
}

/// Where a core comes from. It is built only from our own table and platform, never from a request.
pub fn download_url(id: &str) -> Result<String> {
    if !offered(id) {
        return err(format!("{id:?} is not a core this server offers"));
    }
    let Some(p) = platform_path() else {
        return err(
            "there are no prebuilt cores for this platform; install them with your system's packages or place them in the cores folder",
        );
    };
    Ok(format!("https://{DOWNLOAD_HOST}/nightly/{p}/latest/{}.zip", file_name(id)))
}

#[derive(Serialize, Deserialize)]
struct Record {
    sha256: String,
    source: String,
    #[serde(rename = "installedAt")]
    installed_at: i64,
}

impl Manager {
    fn record(&self, id: &str) -> (String, i64) {
        let Ok(b) = fs::read(self.data_dir().join(format!("{id}.core.json"))) else { return (String::new(), 0) };
        match serde_json::from_slice::<Record>(&b) {
            Ok(r) => (r.sha256, r.installed_at),
            Err(_) => (String::new(), 0),
        }
    }
}

/// The installs under way, by folder and core, for [`Manager::install_progress`]. The module is one
/// long-running process, so another call can read what an install is doing.
static DOWNLOADS: LazyLock<Mutex<HashMap<String, Arc<Download>>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
pub(crate) struct Download {
    pub(crate) got: AtomicI64,
    pub(crate) total: AtomicI64,
}

fn download_key(dir: &Path, id: &str) -> String {
    format!("{}\0{id}", dir.display())
}

/// Takes the install out of the list when it ends, however it ends.
struct InProgress {
    key: String,
    d: Arc<Download>,
}

impl Drop for InProgress {
    fn drop(&mut self) {
        let mut m = DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(&self.key).is_some_and(|x| Arc::ptr_eq(x, &self.d)) {
            m.remove(&self.key);
        }
    }
}

impl Manager {
    /// Says how far an install under way has got with the file it's fetching now: the bytes
    /// received, and the size the download server gave, 0 when it didn't give one. A core with
    /// support files fetches those after itself, and the count starts again for them. `None` when
    /// the core isn't being installed.
    pub fn install_progress(&self, id: &str) -> Option<(i64, i64)> {
        let m = DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner());
        m.get(&download_key(&self.dir, id)).map(|d| (d.got.load(Ordering::Relaxed), d.total.load(Ordering::Relaxed)))
    }

    /// Whether a core needs support files this release can't install yet, so neither can the core.
    pub fn support_unavailable(&self, id: &str) -> bool {
        let assets = traits(id).assets;
        !assets.is_empty() && self.builds.support(assets).is_none()
    }

    /// Downloads one core: from one host, over HTTPS, with its size capped, taking exactly one file
    /// from the archive; checks it against the build the release pinned; and gives it to the host,
    /// which moves it into [`Manager::dir`]. Set `cancel` to stop it. Returns the installed core.
    pub fn install(&self, id: &str, cancel: &AtomicBool) -> Result<Option<Core>> {
        let url = download_url(id)?;
        if !valid_id(id) {
            return err("bad core name");
        }
        let Some(pin) = self.builds.core(id) else {
            return err(format!("this version of the module doesn't list a build of {id} for this system, so it can't be installed"));
        };
        let Some(listed) = self.pins.library(&file_name(id)).cloned() else {
            return err(format!("this version of the module doesn't list a build of {id} for this system, so it can't be installed"));
        };
        if self.dir.as_os_str().is_empty() {
            return err("this server has no place where a core may run");
        }
        if self.support_unavailable(id) {
            return err(format!(
                "The support files {id} needs can't be installed yet in this version of WittyPlay, so it wasn't installed."
            ));
        }
        let Some(native) = &self.native else { return err("this server has no way to place a core where it may run") };
        let data = self.data_dir().to_path_buf();
        fs::create_dir_all(&data)?;
        let d = Arc::new(Download::default());
        let key = download_key(&self.dir, id);
        DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), d.clone());
        let _live = InProgress { key, d: d.clone() };
        // A core the package was built with, or one put there by hand, is used, and nothing is downloaded.
        let ready = match self.packaged_core(id)? {
            Some(lib) => Some((lib, "the package".to_owned())),
            None => self.put_by_hand(id, &listed.sha256).map(|lib| (lib, format!("the {DOWNLOADED} folder"))),
        };
        let (lib, url) = match ready {
            Some(ready) => ready,
            None => {
                let body = self.fetch_bytes(&url, Some(&d), cancel)?;
                (extract_one(&body, &file_name(id)).map_err(|e| Error(format!("unpacking {id}: {e}")))?, url)
            }
        };
        let sum = hex(&Sha256::digest(&lib));
        if (!pin.sha256.is_empty() && !pin.sha256.eq_ignore_ascii_case(&sum))
            || (pin.size != 0 && pin.size != lib.len() as u64)
            || !listed.sha256.eq_ignore_ascii_case(&sum)
            || listed.size != lib.len() as u64
        {
            return err(CHANGED_AT_SOURCE);
        }
        let staged = data.join(file_name(id));
        write_file(&staged, &lib, 0o755)?;
        let placed = match native.verify(&staged) {
            Ok(p) => p,
            Err(e) => {
                let _ = fs::remove_file(&staged);
                return err(format!("the host would not take this core: {e}"));
            }
        };
        let _ = fs::remove_file(&staged);
        let assets = traits(id).assets;
        if !assets.is_empty()
            && let Err(e) = self.install_assets(assets, Some(&d), cancel)
        {
            let _ = fs::remove_file(&placed);
            if e.0 == CHANGED_AT_SOURCE {
                return Err(e);
            }
            return err(format!("installing {id}'s support files: {e}"));
        }
        let rec = serde_json::to_vec(&Record {
            sha256: sum,
            source: url,
            installed_at: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0),
        })
        .map_err(|e| Error(e.to_string()))?;
        write_file(&data.join(format!("{id}.core.json")), &rec, 0o644)?;
        Ok(self.find(id))
    }

    /// The package's own build of a core, when it has one: `starter/core/`, beside the support files' folder.
    fn packaged_core(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let Some(folder) = self.packaged.as_deref().and_then(Path::parent) else { return Ok(None) };
        match fs::read(folder.join("starter/core").join(file_name(id))) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The core out of a download put into [`DOWNLOADED`] by hand, when it is the one this release lists. Any other is
    /// left alone, as if it weren't there.
    fn put_by_hand(&self, id: &str, sha256: &str) -> Option<Vec<u8>> {
        let file = fs::File::open(self.data_dir().join(DOWNLOADED).join(format!("{}.zip", file_name(id)))).ok()?;
        let mut body = Vec::new();
        file.take(MAX_DOWNLOAD + 1).read_to_end(&mut body).ok().filter(|n| *n as u64 <= MAX_DOWNLOAD)?;
        extract_one(&body, &file_name(id)).ok().filter(|lib| hex(&Sha256::digest(lib)).eq_ignore_ascii_case(sha256))
    }

    /// The package's copy of a support file, when it has one.
    fn packaged_bytes(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let Some(folder) = &self.packaged else { return Ok(None) };
        let file = match fs::File::open(folder.join(format!("{name}.zip"))) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut b = Vec::new();
        file.take(MAX_DOWNLOAD + 1).read_to_end(&mut b)?;
        Ok(Some(b))
    }

    /// Unpacks a core's support files into the system folder: the package's copy, or else from the
    /// same host as the cores. The name comes
    /// from our own table. Nothing may land outside that folder.
    pub(crate) fn install_assets(&self, name: &str, d: Option<&Arc<Download>>, cancel: &AtomicBool) -> Result<()> {
        let Some(system) = &self.system else { return err("there is no system folder to put them in") };
        let Some(pin) = self.builds.support(name) else {
            return err(format!("this version of the module doesn't pin the {name} files, so they can't be installed"));
        };
        let body = match self.packaged_bytes(name)? {
            Some(b) => b,
            None => self.fetch_bytes(&format!("https://{DOWNLOAD_HOST}/assets/system/{name}.zip"), d, cancel)?,
        };
        if !pin.sha256.eq_ignore_ascii_case(&hex(&Sha256::digest(&body))) || (pin.size != 0 && pin.size != body.len() as u64) {
            return err(CHANGED_AT_SOURCE);
        }
        let mut zr = zip::ZipArchive::new(Cursor::new(body)).map_err(|e| Error(e.to_string()))?;
        let mut total: u64 = 0;
        for i in 0..zr.len() {
            total += zr.by_index_raw(i).map_err(|e| Error(e.to_string()))?.size();
            if total > MAX_ASSETS {
                return err("the files are larger than any core's should be");
            }
        }
        for i in 0..zr.len() {
            let mut f = zr.by_index(i).map_err(|e| Error(e.to_string()))?;
            let fname = f.name().map_err(|e| Error(e.to_string()))?.into_owned();
            if !is_local(&fname) {
                return err(format!("the archive names a path outside its folder: {fname:?}"));
            }
            let out = system.join(&fname);
            if fname.ends_with('/') {
                fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut b = Vec::new();
            f.by_ref().take(MAX_ASSETS + 1).read_to_end(&mut b)?;
            write_file(&out, &b, 0o644)?;
        }
        Ok(())
    }

    /// Downloads one file, counting what arrives in `d` when it's given.
    pub(crate) fn fetch_bytes(&self, url: &str, d: Option<&Arc<Download>>, cancel: &AtomicBool) -> Result<Vec<u8>> {
        let Some(fetch) = &self.fetch else { return err("this server has no way to download a core") };
        let check = |to: &str, via: usize| -> std::result::Result<(), String> {
            let ok = url::Url::parse(to).is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some(DOWNLOAD_HOST));
            if !ok || via > 3 { Err("the download tried to go somewhere else".into()) } else { Ok(()) }
        };
        let got = fetch.get(&FetchRequest { url, timeout: Some(DOWNLOAD_TIMEOUT), idle: None, redirect: &check });
        let resp = got.map_err(|e| match e {
            FetchError::Refused(m) | FetchError::Other(m) => Error(m),
        })?;
        if resp.status != 200 {
            return err(format!("the download server answered {}", status_line(resp.status)));
        }
        if let Some(d) = d {
            d.got.store(0, Ordering::Relaxed);
            d.total.store(resp.content_length.map(|n| n as i64).unwrap_or(0).max(0), Ordering::Relaxed);
        }
        let mut body = Counting { r: resp.body, d, cancel };
        let mut b = Vec::new();
        (&mut body).take(MAX_DOWNLOAD + 1).read_to_end(&mut b)?;
        if b.len() as u64 > MAX_DOWNLOAD {
            return err("the download is larger than any core should be");
        }
        Ok(b)
    }

    /// Deletes a core we installed. Cores elsewhere belong to whoever put them there.
    pub fn remove(&self, id: &str) -> Result<()> {
        if !valid_id(id) {
            return err("bad core name");
        }
        if self.dir.as_os_str().is_empty() {
            return err("this server has no place where a core may run");
        }
        let file = fs::remove_file(self.dir.join(file_name(id)));
        // The record of the install goes with the core, even when the host has already taken the file away.
        let _ = fs::remove_file(self.data_dir().join(format!("{id}.core.json")));
        Ok(file?)
    }
}

/// Caps what a core's support files may unpack to.
const MAX_ASSETS: u64 = 256 << 20;

/// Adds what it reads to a download's count, and stops when told to.
struct Counting<'a> {
    r: Box<dyn Read + Send>,
    d: Option<&'a Arc<Download>>,
    cancel: &'a AtomicBool,
}

impl Read for Counting<'_> {
    fn read(&mut self, p: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("the download was canceled"));
        }
        let n = self.r.read(p)?;
        if let Some(d) = self.d {
            d.got.fetch_add(n as i64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

/// Whether a relative path stays inside the folder it's in: not empty, not rooted, and never
/// climbing above where it starts.
pub(crate) fn is_local(rel: &str) -> bool {
    use std::path::Component;
    if rel.is_empty() {
        return false;
    }
    let mut depth: i32 = 0;
    for c in Path::new(rel).components() {
        match c {
            Component::Prefix(_) | Component::RootDir => return false,
            Component::CurDir => {}
            Component::ParentDir => depth -= 1,
            Component::Normal(n) => {
                if cfg!(windows) && crate::util::reserved_name(&n.to_string_lossy()) {
                    return false;
                }
                depth += 1;
            }
        }
        if depth < 0 {
            return false;
        }
    }
    true
}

/// Takes the named file from the top of a zip and ignores the rest.
pub(crate) fn extract_one(data: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut zr = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| Error(e.to_string()))?;
    for i in 0..zr.len() {
        let size = {
            let f = zr.by_index_raw(i).map_err(|e| Error(e.to_string()))?;
            if f.name().map_err(|e| Error(e.to_string()))? != name {
                continue;
            }
            f.size()
        };
        if size > MAX_DOWNLOAD {
            return err("the core is larger than any core should be");
        }
        let mut f = zr.by_index(i).map_err(|e| Error(e.to_string()))?;
        let mut out = Vec::new();
        f.by_ref().take(MAX_DOWNLOAD + 1).read_to_end(&mut out)?;
        if out.len() as u64 > MAX_DOWNLOAD {
            return err("the core is larger than any core should be");
        }
        return Ok(out);
    }
    err("the archive does not hold the expected file")
}

#[cfg(test)]
mod tests;
