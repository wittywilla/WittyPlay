// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The emulators as they stand on this machine: what is installed, what can be, what runs here, what is missing for
//! it, and what can play a console's games (Go's rpc/docker.go catalog, installs and offers).

use super::launch::fits;
use super::{Docker, Job, NO_EMULATOR, OFF, lock};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use wittyplay_docker::{Backend, RUNTIME_DOCKER, RUNTIME_HOST, RUNTIME_LOCAL};
use wittyplay_emulators::{Cancel, Emulator, Error as EmuError, Installed, Requires, builtin, find, for_system, url_host};

/// One firmware file an emulator wants, and whether it's in the BIOS folder.
#[derive(Debug, Clone, Serialize)]
pub struct BiosStatus {
    /// Its name, which may be a pattern.
    pub name: String,
    /// There is one.
    pub present: bool,
    /// What it's for.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// An install record, as the page reads it.
#[derive(Debug, Clone, Serialize)]
pub struct InstalledJson {
    /// The emulator.
    pub id: String,
    /// Its version.
    pub version: String,
    /// The hash it was checked against.
    pub sha256: String,
    /// Where it came from.
    pub source: String,
    /// When, in seconds.
    #[serde(rename = "installedAt")]
    pub installed_at: i64,
}

impl From<&Installed> for InstalledJson {
    fn from(i: &Installed) -> Self {
        InstalledJson {
            id: i.id.clone(),
            version: i.version.clone(),
            sha256: i.sha256.clone(),
            source: i.source.clone(),
            installed_at: i.installed_at,
        }
    }
}

/// An emulator added by hand, as the list says it.
#[derive(Debug, Clone, Serialize)]
pub struct ManualSummary {
    /// Where its own project is.
    pub download: String,
    /// What to know.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// One emulator in the list, as this machine sees it.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntry {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The consoles it plays.
    pub systems: Vec<String>,
    /// Its licence.
    pub license: String,
    /// Where the licence is.
    #[serde(rename = "licenseUrl", skip_serializing_if = "String::is_empty")]
    pub license_url: String,
    /// Its project.
    pub upstream: String,
    /// The version in the list.
    pub version: String,
    /// Its licence forbids commercial use.
    #[serde(rename = "nonCommercial", skip_serializing_if = "std::ops::Not::not")]
    pub non_commercial: bool,
    /// Unfinished.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub experimental: bool,
    /// Needs firmware of the owner's own.
    #[serde(rename = "needsBios", skip_serializing_if = "std::ops::Not::not")]
    pub needs_bios: bool,
    /// `pipe` or `kasmvnc`.
    pub stream: String,
    /// What it asks of the machine.
    #[serde(skip_serializing_if = "is_no_requirement")]
    pub requires: Requires,
    /// The download's size.
    #[serde(rename = "downloadBytes", skip_serializing_if = "is_zero")]
    pub download_bytes: i64,
    /// What is installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<InstalledJson>,
    /// The list has a newer version than what is installed.
    #[serde(rename = "updateAvailable")]
    pub update_available: bool,
    /// It can be installed from here.
    pub installable: bool,
    /// Why not.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// It can be played now.
    pub runnable: bool,
    /// Why not yet.
    #[serde(rename = "whyNot", skip_serializing_if = "String::is_empty")]
    pub why_not: String,
    /// The install under way or last made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<Job>,
    /// The firmware it wants.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bios: Vec<BiosStatus>,
    /// Added by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual: Option<ManualSummary>,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

fn is_no_requirement(r: &Requires) -> bool {
    r.memory_mb == 0 && r.cpus == 0.0 && !r.gpu
}

/// An emulator that could play a game, for the game's page.
#[derive(Debug, Clone, Serialize)]
pub struct Offer {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// How it is shown.
    pub stream: String,
    /// Unfinished.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub experimental: bool,
    /// Needs firmware.
    #[serde(rename = "needsBios", skip_serializing_if = "std::ops::Not::not")]
    pub needs_bios: bool,
    /// It can start a game now.
    pub ready: bool,
    /// Why not.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// Matches a name against a pattern with `*`, `?` and `[...]` as Go's `path.Match` does, for what the BIOS list names.
fn glob_match(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some(('*', rest)) => (0..=n.len()).any(|i| !n[..i].contains(&'/') && go(rest, &n[i..])),
            Some(('?', rest)) => !n.is_empty() && n[0] != '/' && go(rest, &n[1..]),
            Some(('[', rest)) => {
                let Some(end) = rest.iter().position(|c| *c == ']') else { return false };
                let (set, rest) = (&rest[..end], &rest[end + 1..]);
                let Some((&c, tail)) = n.split_first() else { return false };
                let (neg, set) = match set.split_first() {
                    Some(('^', s)) => (true, s),
                    _ => (false, set),
                };
                let mut hit = false;
                let mut i = 0;
                while i < set.len() {
                    if i + 2 < set.len() && set[i + 1] == '-' {
                        hit |= set[i] <= c && c <= set[i + 2];
                        i += 3;
                    } else {
                        hit |= set[i] == c;
                        i += 1;
                    }
                }
                hit != neg && go(rest, tail)
            }
            Some((&c, rest)) => n.first() == Some(&c) && go(rest, &n[1..]),
        }
    }
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    go(&p, &n)
}

impl Docker {
    /// What the emulator wants in the BIOS folder, and what's there. Nothing is said until the server has said
    /// where the folder is.
    pub fn bios_status(&self, e: &Emulator) -> Vec<BiosStatus> {
        let dir = self.system_dir();
        if dir.is_empty() || e.bios.is_empty() {
            return Vec::new();
        }
        let mut names: Vec<String> = Vec::new();
        if let Ok(list) = std::fs::read_dir(&dir) {
            for (i, d) in list.flatten().enumerate() {
                if i >= 10_000 {
                    break;
                }
                let name = d.file_name().to_string_lossy().to_lowercase();
                let is_dir = d.file_type().is_ok_and(|t| t.is_dir());
                // A folder counts only with something in it.
                if !is_dir || std::fs::read_dir(d.path()).is_ok_and(|mut r| r.next().is_some()) {
                    names.push(name);
                }
            }
        }
        e.bios
            .iter()
            .map(|f| {
                let want = f.name.to_lowercase();
                BiosStatus { name: f.name.clone(), present: names.iter().any(|n| glob_match(&want, n)), note: f.note.clone() }
            })
            .collect()
    }

    /// Whether any of the firmware it wants is there.
    pub fn has_any_bios(&self, e: &Emulator) -> bool {
        self.bios_status(e).iter().any(|s| s.present)
    }

    /// The job for an emulator's install.
    pub fn job(&self, id: &str) -> Option<Job> {
        lock(&self.st).jobs.get(id).cloned()
    }

    /// Asks for an install to stop.
    pub fn cancel_install(&self, id: &str) -> bool {
        let g = lock(&self.st);
        match g.jobs.get(id).filter(|j| j.state == "running") {
            Some(j) => {
                j.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Starts installing an emulator, in the background.
    pub fn install(self: &Arc<Self>, id: &str) -> Result<Job, InstallError> {
        if !self.settings().enabled {
            return Err(InstallError::Off);
        }
        let Some(inst) = self.inst.clone() else {
            return Err(InstallError::Other("this module has no folder of its own to install into".into()));
        };
        let Some(e) = find(id) else { return Err(InstallError::NoEmulator) };
        if e.manual.is_some() || e.own {
            return Err(InstallError::Emulators(EmuError::Manual));
        }
        let cancel = Cancel::new();
        let out = {
            let mut g = lock(&self.st);
            if g.jobs.get(id).is_some_and(|j| j.state == "running") {
                return Err(InstallError::Emulators(EmuError::Busy));
            }
            let j = Job {
                id: id.to_string(),
                state: "running".into(),
                phase: wittyplay_emulators::install::PHASE_DOWNLOADING.into(),
                got: 0,
                total: -1,
                resumed: 0,
                error: String::new(),
                installed: None,
                started: wittyplay_docker::rfc3339::format(super::launch::now_secs()),
                cancel: cancel.clone(),
            };
            g.jobs.insert(id.to_string(), j.clone());
            j
        };
        let src = inst.artifact(&e).map(|a| url_host(&a.url)).unwrap_or_default();
        tracing::info!(cat = "emulators", emulator = id, version = %e.version, source = %src, audit = "yes", "emulator install started");
        // The longest an install may take, whatever it is doing.
        let timer = cancel.clone();
        let st = self.st.clone();
        let (idc, ec) = (id.to_string(), e.clone());
        tokio::spawn(async move {
            let (inst2, cancel2) = (inst.clone(), cancel.clone());
            let ec2 = ec.clone();
            let run = tokio::task::spawn_blocking(move || inst2.install(&cancel2, &ec2));
            let limit = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(45 * 60)).await;
                timer.cancel();
            });
            let res = run.await.unwrap_or_else(|_| Err(EmuError::msg("the install stopped unexpectedly")));
            limit.abort();
            let mut g = lock(&st);
            let Some(j) = g.jobs.get_mut(&idc) else { return };
            match res {
                Err(_) if cancel.is_cancelled() => {
                    (j.state, j.error) = ("cancelled".into(), String::new());
                    tracing::info!(cat = "emulators", emulator = %idc, version = %ec.version, audit = "yes", "emulator install cancelled");
                }
                Err(EmuError::Hash { expected, got }) => {
                    j.state = "failed".into();
                    j.error = EmuError::Hash { expected: expected.clone(), got: got.clone() }.to_string();
                    tracing::warn!(cat = "emulators", emulator = %idc, version = %ec.version, source = %src, expected = %expected, actual = %got, audit = "yes", "an emulator's download doesn't match its pinned hash");
                }
                Err(e) => {
                    (j.state, j.error) = ("failed".into(), e.to_string());
                    tracing::warn!(cat = "emulators", emulator = %idc, version = %ec.version, source = %src, err = %e, audit = "yes", "docker: installing an emulator");
                }
                Ok(got) => {
                    (j.state, j.phase) = ("done".into(), wittyplay_emulators::install::PHASE_DONE.into());
                    if got.unverified {
                        tracing::warn!(cat = "emulators", emulator = %idc, version = %got.version, sha256 = %got.sha256, audit = "yes", "an emulator was installed without a hash to check it against; it won't be run");
                    } else {
                        tracing::info!(cat = "emulators", emulator = %idc, version = %got.version, sha256 = %got.sha256, audit = "yes", "emulator installed");
                    }
                    j.installed = Some(got);
                }
            }
        });
        Ok(out)
    }

    /// The list as it stands on this machine.
    pub fn catalog(&self) -> Result<Vec<CatalogEntry>, String> {
        let m = builtin().map_err(|e| e.to_string())?;
        let set = self.settings();
        let machine = lock(&self.st).machine.clone();
        let (goos, goarch) = self.platform();
        let mut out = Vec::with_capacity(m.emulators.len());
        for e in &m.emulators {
            let mut c = CatalogEntry {
                id: e.id.clone(),
                name: e.name.clone(),
                systems: e.systems.clone(),
                license: e.license.clone(),
                license_url: e.license_url.clone(),
                upstream: e.upstream.clone(),
                version: e.version.clone(),
                non_commercial: e.non_commercial,
                experimental: e.experimental,
                needs_bios: e.needs_bios,
                stream: e.stream.clone(),
                requires: e.requires.clone(),
                download_bytes: 0,
                installed: None,
                update_available: false,
                installable: true,
                why: String::new(),
                runnable: false,
                why_not: String::new(),
                job: None,
                bios: self.bios_status(e),
                manual: None,
            };
            let inst = if self.inst.is_some() { self.installed(e) } else { None };
            if let Some(i) = &inst {
                c.installed = Some(i.into());
                // One added by hand is whatever its owner installed: there's nothing to update it to, and its
                // version often can't be read at all.
                c.update_available = e.manual.is_none() && i.version != e.version;
            }
            let art = e.for_platform(&goos, &goarch);
            if let Some(man) = &e.manual {
                // Never downloaded: added by hand.
                c.installable = false;
                c.why = format!("it's never downloaded: install it yourself from {}, then add it here", man.download);
                c.manual = Some(ManualSummary { download: man.download.clone(), notes: man.notes.clone() });
            } else if self.inst.is_none() {
                (c.installable, c.why) = (false, "the server gave this module no folder of its own to install into".into());
            } else if e.non_commercial {
                (c.installable, c.why) = (false, EmuError::NonCommercial.to_string());
            } else if art.is_none() {
                (c.installable, c.why) = (false, format!("{} ({goos}/{goarch})", EmuError::NoArtifact));
            } else if art.is_some_and(|a| a.placeholder()) {
                (c.installable, c.why) = (false, EmuError::Placeholder.to_string());
            }
            if let Some(a) = art {
                c.download_bytes = a.size;
            }
            c.job = self.job(&e.id);
            let image = set.images.get(&e.id).filter(|i| !i.is_empty()).cloned().unwrap_or_else(|| e.image.pinned());
            if inst.is_none() && (image.is_empty() || set.runtime != RUNTIME_DOCKER) {
                // Not installed: nothing to say yet.
            } else if inst.as_ref().is_some_and(|i| i.unverified) {
                c.why_not = "It was installed from a download nobody had checked, so it isn't run. Install it again.".into();
            } else if set.runtime == RUNTIME_DOCKER && image.is_empty() {
                c.why_not = "No container image is pinned for it yet. Build one from docker/images in WittyPlay and set it under “Your own image for each”.".into();
            } else if set.overrides.get(&e.id) == Some(&Backend::Process) {
                c.why_not = "It's set to “Not offered”.".into();
            } else {
                let why = fits(e, &set, &machine);
                if why.is_empty() {
                    c.runnable = true;
                } else {
                    c.why_not = why;
                }
            }
            out.push(c);
        }
        Ok(out)
    }

    /// The emulators set up to play a console's games here: installed, or with an image of their own pinned. With the
    /// backend off it's empty.
    pub async fn offers(&self, console: &str, system_dir: &str) -> Vec<Offer> {
        let set = self.settings();
        let mut out = Vec::new();
        if !set.enabled || console.is_empty() {
            return out;
        }
        self.note_system_dir(system_dir);
        for e in for_system(console) {
            if set.overrides.get(&e.id) == Some(&Backend::Process) {
                continue;
            }
            let installed = self.inst.is_some() && self.installed(&e).is_some();
            let unpinned = set.images.get(&e.id).is_none_or(String::is_empty) && e.image.pinned().is_empty();
            if !installed && (set.runtime == RUNTIME_LOCAL || set.runtime == RUNTIME_HOST || unpinned) {
                continue; // nobody has set it up: it isn't offered at all
            }
            let mut o = Offer {
                id: e.id.clone(),
                name: e.name.clone(),
                version: e.version.clone(),
                stream: e.stream.clone(),
                experimental: e.experimental,
                needs_bios: e.needs_bios,
                ready: false,
                why: String::new(),
            };
            if e.manual.is_some() {
                // Added by hand: it's whatever version its owner installed, which may not be known.
                o.version = String::new();
                if let Some(v) = self.installed(&e).filter(|i| i.version != "unknown").map(|i| i.version) {
                    o.version = v;
                }
            }
            match self.ready(&e, console).await {
                Err(no) => o.why = no.text,
                Ok(_) if e.needs_bios && !self.bios_status(&e).is_empty() && !self.has_any_bios(&e) => {
                    o.why = format!("{} needs firmware of your own, and none was found in this server's BIOS folder.", e.name);
                }
                Ok(_) => o.ready = true,
            }
            out.push(o);
        }
        out
    }

    /// [`Docker::offers`] for every console an emulator in the list plays, those with none left out.
    pub async fn console_offers(&self, system_dir: &str) -> HashMap<String, Vec<Offer>> {
        let mut out = HashMap::new();
        let Ok(m) = builtin() else { return out };
        if !self.settings().enabled {
            return out;
        }
        for e in &m.emulators {
            for c in &e.systems {
                if out.contains_key(c) {
                    continue;
                }
                let list = self.offers(c, system_dir).await;
                if !list.is_empty() {
                    out.insert(c.clone(), list);
                }
            }
        }
        out
    }

    /// Where an administrator drops an emulator's program for it to be found, for one added by hand.
    pub fn drop_folder(&self, id: &str) -> Option<std::path::PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("manual").join(id))
    }
}

/// Why an install didn't start.
#[derive(Debug)]
pub enum InstallError {
    /// The backend is off.
    Off,
    /// There's no such emulator.
    NoEmulator,
    /// The emulators crate's own words (manual, busy).
    Emulators(EmuError),
    /// Anything else.
    Other(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Off => f.write_str(OFF),
            InstallError::NoEmulator => f.write_str(NO_EMULATOR),
            InstallError::Emulators(e) => e.fmt(f),
            InstallError::Other(s) => f.write_str(s),
        }
    }
}

/// The checks that look into a folder for an emulator added by hand: used by the routes.
pub fn dir_exists(p: &Path) -> bool {
    p.is_dir()
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    /// The firmware names match as Go's `path.Match` does.
    #[test]
    fn firmware_names_match() {
        assert!(glob_match("prod.keys", "prod.keys"));
        assert!(glob_match("scph*.bin", "scph1001.bin"));
        assert!(glob_match("scph10?1.bin", "scph1001.bin"));
        assert!(glob_match("[a-c]x", "bx") && !glob_match("[a-c]x", "dx") && glob_match("[^a-c]x", "dx"));
        assert!(!glob_match("prod.keys", "title.keys") && !glob_match("*.bin", "a/b.bin"));
    }
}
