// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where the module's `tracing` records go: one JSON line each on standard error, which is where the
//! host reads a module's log (`level` and `message`, then the record's own fields, such as `cat` and
//! `topic`). The level is `WITTY_LOG` (`error`, `warn`, `info`, `debug` or `trace`; `info` when it says
//! nothing else). The SDK keeps no subscriber of its own, so a module that logs sets this one up.

use serde_json::{Map, Value};
use std::io::Write;
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// Sends the module's records to standard error from now on.
pub fn init() {
    let level = std::env::var("WITTY_LOG").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(LevelFilter::INFO);
    let _ = tracing::subscriber::set_global_default(Lines { level });
}

/// Writes each record as a line of JSON.
struct Lines {
    level: LevelFilter,
}

impl Subscriber for Lines {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        *m.level() <= self.level
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(self.level)
    }

    // The module has no spans worth keeping: every one is the same, and nothing is recorded in it.
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, e: &Event<'_>) {
        let mut line = Map::new();
        line.insert("level".into(), Value::from(e.metadata().level().as_str()));
        e.record(&mut Fields(&mut line));
        if let Ok(mut text) = serde_json::to_string(&Value::Object(line)) {
            text.push('\n');
            let _ = std::io::stderr().lock().write_all(text.as_bytes());
        }
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// A record's fields, as JSON.
struct Fields<'a>(&'a mut Map<String, Value>);

impl Visit for Fields<'_> {
    fn record_str(&mut self, f: &Field, v: &str) {
        self.0.insert(f.name().into(), Value::from(v));
    }

    fn record_i64(&mut self, f: &Field, v: i64) {
        self.0.insert(f.name().into(), Value::from(v));
    }

    fn record_u64(&mut self, f: &Field, v: u64) {
        self.0.insert(f.name().into(), Value::from(v));
    }

    fn record_bool(&mut self, f: &Field, v: bool) {
        self.0.insert(f.name().into(), Value::from(v));
    }

    fn record_f64(&mut self, f: &Field, v: f64) {
        self.0.insert(f.name().into(), Value::from(v));
    }

    fn record_debug(&mut self, f: &Field, v: &dyn std::fmt::Debug) {
        self.0.insert(f.name().into(), Value::from(format!("{v:?}")));
    }
}
