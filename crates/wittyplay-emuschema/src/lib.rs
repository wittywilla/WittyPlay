// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Writes `<id>.json` for each standalone emulator: every setting it has, read from the
//! definitions in its own source at the version WittyPlay runs, with where each lives in the
//! emulator's settings file, its type, its default and, where the source lists them, its choices.
//!
//! ```text
//! cargo run -p wittyplay-emuschema                 # every emulator
//! cargo run -p wittyplay-emuschema -- -emulator dolphin -cache /tmp/emusrc
//! ```
//!
//! It reads the source over HTTPS from raw.githubusercontent.com (or, for Ryujinx, its own
//! forge), at a tag, and nothing else. A setting that is a path, an address, the updater or
//! anything else that reaches outside the sandbox is written fixed: never offered, always its
//! default.
//!
//! The output goes where `wittyplay-emulators` reads it from: `data/schemas/<id>.json`.

mod build;
mod cemu;
mod cpp;
mod dolphin;
mod flycast;
mod lichii;
mod melonds;
mod net;
mod pcsx2;
mod ppsspp;
mod rpcs3;
mod ryujinx;
mod xemu;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::Value as Json;
use wittyplay_emulators::offered;
use wittyplay_emulators::schemas::SchemaFile;

use crate::build::{KeyPrefix, Opt, settings};

pub use crate::net::Http;

/// The source files of one emulator, by their path in its repository.
pub type Files = HashMap<String, String>;

/// A file of the fetched source, or empty when it wasn't fetched.
pub(crate) fn file<'a>(files: &'a Files, path: &str) -> &'a str {
    files.get(path).map_or("", String::as_str)
}

/// Finds a fetched file by the end of its path.
pub(crate) fn file_of<'a>(files: &'a Files, suffix: &str) -> &'a str {
    files.iter().find(|(p, _)| p.ends_with(suffix)).map_or("", |(_, s)| s.as_str())
}

/// A table that keeps the order its keys were first asked for in.
pub(crate) struct Ordered<V> {
    order: Vec<String>,
    map: HashMap<String, V>,
}

impl<V> Default for Ordered<V> {
    fn default() -> Self {
        Ordered { order: Vec::new(), map: HashMap::new() }
    }
}

impl<V: Default> Ordered<V> {
    /// The value at a key, made the first time it is asked for.
    pub(crate) fn get(&mut self, key: &str) -> &mut V {
        if !self.map.contains_key(key) {
            self.order.push(key.to_string());
            self.map.insert(key.to_string(), V::default());
        }
        self.map.get_mut(key).expect("just made")
    }

    /// The keys and values in the order the keys first came.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.order.iter().map(|k| (k, &self.map[k]))
    }
}

/// Where one emulator's settings are defined, and how to read them.
pub struct Source {
    /// The emulator's id.
    pub id: &'static str,
    /// Its repository on GitHub.
    pub repo: &'static str,
    /// The tag (or commit) WittyPlay runs.
    pub tag: &'static str,
    /// What the schema says it was read from, where the tag isn't the version.
    pub version: &'static str,
    /// Paths in the repository, read in this order.
    pub files: &'static [&'static str],
    extract: fn(&Files) -> Result<Vec<Opt>, String>,
    key_prefix: Option<KeyPrefix>,
    /// For a project not on GitHub: the address a file's path is added to.
    raw: &'static str,
    /// For a project not on GitHub: the page the schema names as its source.
    home: &'static str,
}

/// The versions WittyPlay runs. Each tag was checked against the project's own repository. In the
/// order of their ids.
pub static SOURCES: [Source; 10] = [
    Source {
        id: "cemu",
        repo: "cemu-project/Cemu",
        tag: "v2.6",
        version: "",
        files: cemu::FILES,
        extract: cemu::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
    Source {
        id: "dolphin",
        repo: "dolphin-emu/dolphin",
        tag: "2609b",
        version: "",
        files: dolphin::FILES,
        extract: dolphin::extract,
        key_prefix: Some(dolphin::prefix),
        raw: "",
        home: "",
    },
    Source {
        id: "flycast",
        repo: "flyinghead/flycast",
        tag: "v2.7",
        version: "",
        files: flycast::FILES,
        extract: flycast::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
    Source {
        id: "lichii",
        repo: "zortos293/Lichii",
        tag: "build-160",
        version: "",
        files: lichii::FILES,
        extract: lichii::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
    Source {
        id: "melonds",
        repo: "melonDS-emu/melonDS",
        tag: "1.1",
        version: "",
        files: melonds::FILES,
        extract: melonds::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
    Source {
        id: "pcsx2",
        repo: "PCSX2/pcsx2",
        tag: "v2.8.2",
        version: "",
        files: pcsx2::FILES,
        extract: pcsx2::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
    Source {
        id: "ppsspp",
        repo: "hrydgard/ppsspp",
        tag: "v1.20.4",
        version: "",
        files: ppsspp::FILES,
        extract: ppsspp::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
    // RPCS3 tags its releases v0.0.43 and so on, not each build: build 20582 is this commit.
    Source {
        id: "rpcs3",
        repo: "RPCS3/rpcs3",
        tag: "a90588e7ee8dc10aeaaa9441df674edd48d0d271",
        version: "0.0.43-20582",
        files: rpcs3::FILES,
        extract: rpcs3::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
    // Ryubing's Ryujinx left GitHub for its own Forgejo.
    Source {
        id: "ryujinx",
        repo: "ryubing/ryujinx",
        tag: "1.3.3",
        version: "",
        files: ryujinx::FILES,
        extract: ryujinx::extract,
        key_prefix: None,
        raw: ryujinx::RAW,
        home: ryujinx::HOME,
    },
    Source {
        id: "xemu",
        repo: "xemu-project/xemu",
        tag: "v0.8.139",
        version: "",
        files: xemu::FILES,
        extract: xemu::extract,
        key_prefix: None,
        raw: "",
        home: "",
    },
];

/// The most a source file may be: a few hundred kilobytes at most are expected.
pub const MAX_FILE: usize = 8 << 20;

/// Reads one address. Tests give it fixtures; [`Http`] reads the network.
pub trait Fetch {
    /// The body at `url`, or why it couldn't be read.
    fn get(&self, url: &str) -> Result<Vec<u8>, String>;
}

/// What one emulator's run made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// How many settings the schema holds.
    pub settings: usize,
    /// How many of them a page offers (the rest are fixed).
    pub offered: usize,
    /// The options left out, and why.
    pub skipped: Vec<String>,
}

/// The emulator's source, found by id.
pub fn source(id: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|s| s.id == id)
}

impl Source {
    /// Where one file of this emulator's source is read from.
    pub fn url(&self, path: &str) -> String {
        if self.raw.is_empty() {
            format!("https://raw.githubusercontent.com/{}/{}/{}", self.repo, self.tag, path)
        } else {
            format!("{}{}", self.raw, path)
        }
    }

    /// Makes the schema from the source files, and the options it left out.
    pub fn schema(&self, files: &Files) -> Result<(SchemaFile, Vec<String>), String> {
        let opts = (self.extract)(files)?;
        let (list, skipped) = settings(&opts, self.key_prefix);
        let version = if self.version.is_empty() { self.tag } else { self.version };
        let source =
            if self.home.is_empty() { format!("https://github.com/{}/tree/{}", self.repo, self.tag) } else { self.home.to_string() };
        Ok((SchemaFile { emulator: self.id.to_string(), version: version.to_string(), source, settings: list }, skipped))
    }
}

/// Reads one file of an emulator's source at its tag, from the cache folder if it's there.
pub fn fetch(src: &Source, path: &str, cache: Option<&Path>, net: &dyn Fetch) -> Result<Vec<u8>, String> {
    let cached = cache.map(|c| path.split('/').fold(c.join(src.repo).join(src.tag), |p, part| p.join(part)));
    if let Some(c) = &cached
        && let Ok(b) = fs::read(c)
    {
        return Ok(b);
    }
    let url = src.url(path);
    let b = net.get(&url)?;
    if b.len() > MAX_FILE {
        return Err(format!("{url}: larger than any source file should be"));
    }
    if let Some(c) = &cached
        && let Some(dir) = c.parent()
        && fs::create_dir_all(dir).is_ok()
    {
        let _ = fs::write(c, &b);
    }
    Ok(b)
}

/// The schema file as it is written: indented by two spaces, a whole number without a fraction,
/// and a line break at the end.
pub fn render(f: &SchemaFile) -> Result<String, String> {
    let mut v = serde_json::to_value(f).map_err(|e| e.to_string())?;
    whole_numbers(&mut v);
    let mut text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    text.push('\n');
    Ok(text)
}

/// Writes a number that has no fraction as an integer (`1`, not `1.0`).
fn whole_numbers(v: &mut Json) {
    match v {
        Json::Number(n) => {
            if n.is_f64()
                && let Some(f) = n.as_f64()
                && f.fract() == 0.0
                && f.abs() < 9.0e18
            {
                *n = serde_json::Number::from(f as i64);
            }
        }
        Json::Array(a) => a.iter_mut().for_each(whole_numbers),
        Json::Object(m) => m.iter_mut().for_each(|(_, x)| whole_numbers(x)),
        _ => {}
    }
}

/// Reads one emulator's source and writes its schema into `out_dir`.
pub fn run(id: &str, out_dir: &Path, cache: Option<&Path>, net: &dyn Fetch) -> Result<Report, String> {
    let src = source(id).ok_or_else(|| format!("no emulator {id:?}"))?;
    let mut files = Files::new();
    for p in src.files {
        let b = fetch(src, p, cache, net)?;
        files.insert((*p).to_string(), String::from_utf8_lossy(&b).into_owned());
    }
    let (f, skipped) = src.schema(&files)?;
    let text = render(&f)?;
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    fs::write(out_dir.join(format!("{id}.json")), text).map_err(|e| e.to_string())?;
    Ok(Report { settings: f.settings.len(), offered: offered(&f.settings).len(), skipped })
}

/// What the command line asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// The emulator to read, or `all`.
    pub emulator: String,
    /// The folder the schemas go in.
    pub out: PathBuf,
    /// A folder to keep the fetched source in, and read it from next time.
    pub cache: Option<PathBuf>,
}

/// The usage text.
pub const USAGE: &str = "usage: wittyplay-emuschema [-emulator <id>|all] [-out <folder>] [-cache <folder>]";

/// Reads the command line: `-emulator`, `-out` and `-cache`, each with one dash or two, and a
/// value after a space or an equals sign.
pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Args, String> {
    let mut got =
        Args { emulator: "all".into(), out: PathBuf::from("crates").join("wittyplay-emulators").join("data").join("schemas"), cache: None };
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let flag = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).ok_or_else(|| format!("unexpected argument {a:?}\n{USAGE}"))?;
        let (name, inline) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, None),
        };
        if matches!(name, "h" | "help") {
            return Err(USAGE.to_string());
        }
        if !matches!(name, "emulator" | "out" | "cache") {
            return Err(format!("unknown flag -{name}\n{USAGE}"));
        }
        let value = match inline {
            Some(v) => v,
            None => it.next().ok_or_else(|| format!("flag -{name} needs a value\n{USAGE}"))?,
        };
        match name {
            "emulator" => got.emulator = value,
            "out" => got.out = PathBuf::from(value),
            _ => got.cache = if value.is_empty() { None } else { Some(PathBuf::from(value)) },
        }
    }
    Ok(got)
}

/// The command: reads the arguments, runs each emulator asked for and says what it made.
pub fn cli<I: IntoIterator<Item = String>>(args: I) -> ExitCode {
    let args = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let ids: Vec<&str> = if args.emulator == "all" { SOURCES.iter().map(|s| s.id).collect() } else { vec![args.emulator.as_str()] };
    let net = Http::new();
    let mut failed = false;
    for id in ids {
        match run(id, &args.out, args.cache.as_deref(), &net) {
            Ok(r) => {
                println!("{id}: {} settings ({} offered)", r.settings, r.offered);
                for s in &r.skipped {
                    println!("  left out {s}");
                }
            }
            Err(e) => {
                eprintln!("{id}: {e}");
                failed = true;
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
