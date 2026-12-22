// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The command line, read as Go's `flag` package read it: `-name` or `--name`, `-name=value` or
//! `-name value`, flags first and then what is left over. Each command lists the flags it takes;
//! a value is checked when it is read, so asking for one afterwards can't fail.

use std::collections::HashMap;
use std::time::Duration;

/// What kind of value a flag takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// On with no value, or `=true` and `=false`.
    Bool,
    /// Any text.
    Text,
    /// A whole number.
    Int,
    /// A number.
    Float,
    /// A length of time, such as `90s` or `1h30m`.
    Time,
}

/// One flag a command takes.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    /// Its name, without the dash.
    pub name: &'static str,
    /// What it takes.
    pub kind: Kind,
    /// What it is when not given; empty for none.
    pub default: &'static str,
    /// What it does, for the usage text.
    pub help: &'static str,
}

impl Spec {
    /// A flag that is on when named.
    pub const fn on(name: &'static str, default: &'static str, help: &'static str) -> Spec {
        Spec { name, kind: Kind::Bool, default, help }
    }
    /// A flag that takes text.
    pub const fn text(name: &'static str, default: &'static str, help: &'static str) -> Spec {
        Spec { name, kind: Kind::Text, default, help }
    }
    /// A flag that takes a whole number.
    pub const fn int(name: &'static str, default: &'static str, help: &'static str) -> Spec {
        Spec { name, kind: Kind::Int, default, help }
    }
    /// A flag that takes a number.
    pub const fn float(name: &'static str, default: &'static str, help: &'static str) -> Spec {
        Spec { name, kind: Kind::Float, default, help }
    }
    /// A flag that takes a length of time.
    pub const fn time(name: &'static str, default: &'static str, help: &'static str) -> Spec {
        Spec { name, kind: Kind::Time, default, help }
    }
}

/// What the command line said.
#[derive(Debug, Default)]
pub struct Parsed {
    values: HashMap<&'static str, String>,
    defaults: HashMap<&'static str, &'static str>,
    /// What came after the flags.
    pub args: Vec<String>,
}

impl Parsed {
    fn get(&self, name: &str) -> &str {
        self.values.get(name).map(String::as_str).or_else(|| self.defaults.get(name).copied()).unwrap_or("")
    }

    /// A text flag.
    pub fn text(&self, name: &str) -> String {
        self.get(name).to_string()
    }

    /// A whole number flag; 0 when it has none.
    pub fn int(&self, name: &str) -> i64 {
        self.get(name).parse().unwrap_or(0)
    }

    /// A number flag; 0 when it has none.
    pub fn float(&self, name: &str) -> f64 {
        self.get(name).parse().unwrap_or(0.0)
    }

    /// A switch.
    pub fn is_on(&self, name: &str) -> bool {
        bool_value(self.get(name)).unwrap_or(false)
    }

    /// A length of time; nothing when it has none.
    pub fn time(&self, name: &str) -> Duration {
        parse_duration(self.get(name)).unwrap_or_default()
    }

    /// Says whether the command line named this flag.
    #[cfg(test)]
    pub fn given(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }
}

/// Reads `1`, `t`, `true` and the like, as Go does.
pub fn bool_value(s: &str) -> Option<bool> {
    match s {
        "1" | "t" | "T" | "true" | "TRUE" | "True" => Some(true),
        "0" | "f" | "F" | "false" | "FALSE" | "False" => Some(false),
        _ => None,
    }
}

/// Reads a length of time as Go writes one: numbers each with a unit, `ns`, `us`, `ms`, `s`, `m`
/// or `h`, such as `250ms` and `1h30m`. A bare `0` is no time.
pub fn parse_duration(s: &str) -> Option<Duration> {
    if s == "0" {
        return Some(Duration::ZERO);
    }
    if s.is_empty() {
        return None;
    }
    let mut rest = s;
    let mut total = 0.0f64;
    while !rest.is_empty() {
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
        let n: f64 = rest[..end].parse().ok()?;
        rest = &rest[end..];
        let unit_end = rest.find(|c: char| c.is_ascii_digit() || c == '.').unwrap_or(rest.len());
        let secs = match &rest[..unit_end] {
            "ns" => 1e-9,
            "us" | "µs" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return None,
        };
        total += n * secs;
        rest = &rest[unit_end..];
    }
    Duration::try_from_secs_f64(total).ok()
}

/// What a command's usage looks like.
pub fn usage(command: &str, specs: &[Spec]) -> String {
    let mut out = format!("Usage of {command}:\n");
    for s in specs {
        let ty = match s.kind {
            Kind::Bool => "",
            Kind::Text => " string",
            Kind::Int => " int",
            Kind::Float => " float",
            Kind::Time => " duration",
        };
        let default = if s.default.is_empty() || (s.kind == Kind::Bool && s.default == "false") {
            String::new()
        } else {
            format!(" (default {})", s.default)
        };
        out.push_str(&format!("  -{}{}\n        {}{}\n", s.name, ty, s.help, default));
    }
    out
}

/// Reads a command line against the flags its command takes. Reading stops at the first thing that
/// isn't a flag, or after `--`.
pub fn parse(command: &str, groups: &[&[Spec]], args: &[String]) -> Result<Parsed, String> {
    let all: Vec<Spec> = groups.iter().flat_map(|g| g.iter().copied()).collect();
    let mut p = Parsed::default();
    for s in &all {
        p.defaults.insert(s.name, s.default);
    }
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            i += 1;
            break;
        }
        let Some(body) =
            a.strip_prefix("--").or_else(|| a.strip_prefix('-')).filter(|b| !b.is_empty() && !b.starts_with('-') && !b.starts_with('='))
        else {
            break;
        };
        i += 1;
        let (name, inline) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (body, None),
        };
        if name == "h" || name == "help" {
            return Err(usage(&format!("wittyplay-probe {command}"), &all));
        }
        let Some(spec) = all.iter().find(|s| s.name == name) else {
            return Err(format!("flag provided but not defined: -{name}\n{}", usage(&format!("wittyplay-probe {command}"), &all)));
        };
        let value = match (spec.kind, inline) {
            (_, Some(v)) => v,
            (Kind::Bool, None) => "true".to_string(),
            (_, None) => {
                let Some(v) = args.get(i) else { return Err(format!("flag needs an argument: -{name}")) };
                i += 1;
                v.clone()
            }
        };
        let ok = match spec.kind {
            Kind::Bool => bool_value(&value).is_some(),
            Kind::Text => true,
            Kind::Int => value.parse::<i64>().is_ok(),
            Kind::Float => value.parse::<f64>().is_ok(),
            Kind::Time => parse_duration(&value).is_some(),
        };
        if !ok {
            return Err(format!("invalid value {value:?} for flag -{name}"));
        }
        p.values.insert(spec.name, value);
    }
    p.args = args[i..].to_vec();
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPECS: &[Spec] = &[
        Spec::int("seconds", "30", "how long"),
        Spec::text("out", "", "a file"),
        Spec::on("v", "false", "say more"),
        Spec::on("frames-on-card", "true", "on the card"),
        Spec::time("load-limit", "5m", "how long to load"),
        Spec::float("every", "5", "seconds between"),
    ];

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_apply_and_flags_override_them() {
        let p = parse("t", &[SPECS], &args(&["-seconds", "12", "--out=a.json", "-v", "left", "over"])).unwrap();
        assert_eq!(p.int("seconds"), 12);
        assert_eq!(p.text("out"), "a.json");
        assert!(p.is_on("v"));
        assert!(p.is_on("frames-on-card"), "a switch keeps its own default");
        assert_eq!(p.time("load-limit"), Duration::from_secs(300));
        assert_eq!(p.float("every"), 5.0);
        assert_eq!(p.args, args(&["left", "over"]));
        assert!(p.given("seconds") && !p.given("every"));
    }

    #[test]
    fn a_switch_can_be_turned_off_and_flags_stop_at_double_dash() {
        let p = parse("t", &[SPECS], &args(&["-frames-on-card=false", "--", "-v"])).unwrap();
        assert!(!p.is_on("frames-on-card"));
        assert!(!p.is_on("v"));
        assert_eq!(p.args, args(&["-v"]));
    }

    #[test]
    fn bad_flags_are_refused_with_a_reason() {
        assert!(parse("t", &[SPECS], &args(&["-nope"])).unwrap_err().contains("not defined: -nope"));
        assert!(parse("t", &[SPECS], &args(&["-seconds", "many"])).unwrap_err().contains("invalid value"));
        assert!(parse("t", &[SPECS], &args(&["-seconds"])).unwrap_err().contains("needs an argument"));
        assert!(parse("t", &[SPECS], &args(&["-load-limit", "5"])).is_err());
        assert!(parse("t", &[SPECS], &args(&["-h"])).unwrap_err().contains("Usage of wittyplay-probe t"));
    }

    #[test]
    fn durations_read_as_go_writes_them() {
        assert_eq!(parse_duration("250ms"), Some(Duration::from_millis(250)));
        assert_eq!(parse_duration("1h30m"), Some(Duration::from_secs(5400)));
        assert_eq!(parse_duration("1.5s"), Some(Duration::from_millis(1500)));
        assert_eq!(parse_duration("0"), Some(Duration::ZERO));
        assert_eq!(parse_duration("10"), None);
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("3x"), None);
    }
}
