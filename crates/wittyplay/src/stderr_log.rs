// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where the module's `tracing` records go: one JSON line each on standard error, which is where the
//! host reads a module's log (`level` and `message`, then the record's own fields, such as `cat` and
//! `topic`). The level is `WITTY_LOG` (`error`, `warn`, `info`, `debug` or `trace`; `info` when it says
//! nothing else). A record naming a topic (see [`crate::log`]) is written whatever the level: an
//! administrator turns topics on at the host, which then keeps those records and drops them otherwise.
//! The SDK keeps no subscriber of its own, so a module that logs sets this one up.

use serde_json::{Map, Value};
use std::io::Write;
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// Sends the module's records to standard error from now on.
pub fn init() {
    let level = std::env::var("WITTY_LOG").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(LevelFilter::INFO);
    let _ = tracing::subscriber::set_global_default(Lines::new(level, |line| {
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }));
}

/// Writes each record as a line of JSON.
pub struct Lines {
    level: LevelFilter,
    write: Box<dyn Fn(String) + Send + Sync>,
}

impl Lines {
    /// Records at `level` and above, and every record naming a topic, handed to `write` one line at a
    /// time.
    pub fn new(level: LevelFilter, write: impl Fn(String) + Send + Sync + 'static) -> Self {
        Self { level, write: Box::new(write) }
    }
}

impl Subscriber for Lines {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        *m.level() <= self.level || (*m.level() <= Level::DEBUG && m.fields().field("topic").is_some())
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(self.level.max(LevelFilter::DEBUG))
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
            (self.write)(text);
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

/// The lines written while a test runs: one subscriber for the whole test process, which games'
/// threads write to as well.
#[cfg(test)]
pub fn capture() -> std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> {
    use std::sync::{Arc, Mutex, OnceLock};
    static SEEN: OnceLock<Arc<Mutex<Vec<Value>>>> = OnceLock::new();
    SEEN.get_or_init(|| {
        let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
        let to = seen.clone();
        // The level a module runs at unless someone asks for more.
        let lines = Lines::new(LevelFilter::INFO, move |line| {
            if let Ok(v) = serde_json::from_str(&line) {
                to.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(v);
            }
        });
        tracing::subscriber::set_global_default(lines).expect("the only subscriber of the test");
        seen
    })
    .clone()
}
