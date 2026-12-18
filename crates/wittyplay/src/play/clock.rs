// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A clock a test can move: milliseconds since 1970, as the Go books kept `time.Time` in a field a test
//! could set.

use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicI64, Ordering};

/// Where "now" comes from.
#[derive(Clone)]
pub struct Clock(Arc<dyn Fn() -> i64 + Send + Sync>);

impl Default for Clock {
    fn default() -> Self {
        Self(Arc::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)))
    }
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clock")
    }
}

impl Clock {
    /// Milliseconds since 1970.
    pub fn now(&self) -> i64 {
        (self.0)()
    }

    /// A clock that stands still until it is moved, and the handle that moves it.
    #[cfg(test)]
    pub fn manual(start_ms: i64) -> (Clock, Arc<AtomicI64>) {
        let t = Arc::new(AtomicI64::new(start_ms));
        let r = t.clone();
        (Clock(Arc::new(move || r.load(Ordering::SeqCst))), t)
    }
}
