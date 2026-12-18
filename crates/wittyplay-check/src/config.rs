// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The command line: the flags the Go tool had, read the way Go's `flag` package read them
//! (`-name value`, `-name=value`, `--name`, and a bare boolean means true).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::duration;

/// Everything a run is told.
#[derive(Debug, Clone, Default)]
pub(crate) struct Config {
    pub console: String,
    pub core: String,
    pub cores_dir: PathBuf,
    pub system_dir: PathBuf,
    pub out: PathBuf,
    pub runner: String,
    pub jobs: usize,
    pub memory_mb: i64,
    pub limit: usize,
    pub every: usize,
    pub seconds: f64,
    pub load_timeout: Duration,
    pub hang: Duration,
    pub install: bool,
    pub smoke: bool,
    pub shots: bool,
    pub keep_going: bool,
    pub trace: bool,
    pub quick: bool,
    pub options: BTreeMap<String, String>,
}

/// What the command line asked for.
pub(crate) enum Parsed {
    /// Print the usage.
    Help,
    /// Run, with these games (folders, files and `@list` files).
    Run(Box<Config>, Vec<String>),
}

pub(crate) const USAGE: &str = "usage: wittyplay-check -console nes -cores-dir DIR -out DIR [flags] folder | file | @list ...
  -console string   console id such as nes, or all (with -install or -smoke)
  -core string      core id, a path to a core file, or all for every core offered for the console (default \"all\")
  -cores-dir string folder holding the cores; installs go here
  -system string    BIOS folder (default: an empty folder in the report folder)
  -out string       report folder, outside the repository
  -runner string    runner program (default: wittyplay-game-runner beside this program)
  -jobs int         games to run at once (default: half the processors)
  -memory-mb int    the runner's memory limit, as on a server (default 2048)
  -limit int        stop after this many games per core
  -every int        test only every Nth game (default 1)
  -seconds float    how much of each game to play, in seconds of game time; a busy machine takes longer (default 30)
  -load-timeout d   how long a game may take to load; a server allows 30s, and a busy machine needs more (default 2m0s)
  -hang d           no frame for this long is a hang (default 1m0s)
  -install          install the console's offered cores with the app's own installer first
  -smoke            with no games: check that each core opens in the sandboxed runner and refuses junk without crashing
  -shots            write each game's last picture, and contact sheets, to the report folder (default true)
  -continue         skip games already in the report folder's results.jsonl, except those too slow to judge
  -quick            only load and play: no state, input or resume checks, for going over a very large library
  -trace            write everything each core says, and what it was refused, to trace-*.log in the report folder
  -options string   core options: key=value,key=value
";

fn default_jobs() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get() / 2).max(1)
}

fn parse_bool(name: &str, v: &str) -> Result<bool, String> {
    match v {
        "1" | "t" | "T" | "true" | "TRUE" | "True" => Ok(true),
        "0" | "f" | "F" | "false" | "FALSE" | "False" => Ok(false),
        _ => Err(format!("invalid boolean value {v:?} for -{name}")),
    }
}

fn parse_num<T: std::str::FromStr>(name: &str, v: &str) -> Result<T, String> {
    v.parse().map_err(|_| format!("invalid value {v:?} for flag -{name}"))
}

/// Reads the arguments after the program's name. Flags come first; the first thing that is not
/// one, and everything after it, is a game.
pub(crate) fn parse(args: &[String]) -> Result<Parsed, String> {
    let mut c = Config {
        core: "all".into(),
        jobs: default_jobs(),
        memory_mb: 2048,
        every: 1,
        seconds: 30.0,
        load_timeout: Duration::from_secs(120),
        hang: Duration::from_secs(60),
        shots: true,
        ..Config::default()
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            i += 1;
            break;
        }
        let Some(flag) = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).filter(|f| !f.is_empty()) else { break };
        i += 1;
        let (name, inline) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, None),
        };
        let value = |i: &mut usize| -> Result<String, String> {
            if let Some(v) = &inline {
                return Ok(v.clone());
            }
            let v = args.get(*i).cloned().ok_or_else(|| format!("flag needs an argument: -{name}"))?;
            *i += 1;
            Ok(v)
        };
        match name {
            "h" | "help" => return Ok(Parsed::Help),
            "console" => c.console = value(&mut i)?,
            "core" => c.core = value(&mut i)?,
            "cores-dir" => c.cores_dir = PathBuf::from(value(&mut i)?),
            "system" => c.system_dir = PathBuf::from(value(&mut i)?),
            "out" => c.out = PathBuf::from(value(&mut i)?),
            "runner" => c.runner = value(&mut i)?,
            "jobs" => c.jobs = parse_num(name, &value(&mut i)?)?,
            "memory-mb" => c.memory_mb = parse_num(name, &value(&mut i)?)?,
            "limit" => c.limit = parse_num(name, &value(&mut i)?)?,
            "every" => c.every = parse_num(name, &value(&mut i)?)?,
            "seconds" => c.seconds = parse_num(name, &value(&mut i)?)?,
            "load-timeout" => c.load_timeout = duration::parse(&value(&mut i)?)?,
            "hang" => c.hang = duration::parse(&value(&mut i)?)?,
            "options" => {
                for kv in value(&mut i)?.split(',').filter(|kv| !kv.is_empty()) {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    c.options.insert(k.to_string(), v.to_string());
                }
            }
            "install" | "smoke" | "shots" | "continue" | "quick" | "trace" => {
                let on = match &inline {
                    Some(v) => parse_bool(name, v)?,
                    None => true,
                };
                match name {
                    "install" => c.install = on,
                    "smoke" => c.smoke = on,
                    "shots" => c.shots = on,
                    "continue" => c.keep_going = on,
                    "quick" => c.quick = on,
                    _ => c.trace = on,
                }
            }
            _ => return Err(format!("flag provided but not defined: -{name}")),
        }
    }
    Ok(Parsed::Run(Box::new(c), args[i..].to_vec()))
}
