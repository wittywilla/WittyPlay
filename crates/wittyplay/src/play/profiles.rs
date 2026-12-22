// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What this module knows of the other profiles on the server.
//!
//! The Go module asked the server for every account with its kind (`adult`, `kids`, `guest`), its display name
//! and when it was last seen. The Host API's `listUsers` answers only `id`, `name`, `admin` and `avatar`. What
//! the module can know of a profile's kind and last visit is therefore what the server told it the last time that
//! profile called one of its routes (`Who`). A profile never seen here has an unknown kind, and is treated as a
//! Kids profile: it must be on the other side's approved list to be a friend, never the other way. That keeps
//! every parental limit, at the cost of a friends list that fills as people open WittyPlay (see the port doc's
//! gaps).

use crate::web::Who;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// What the module saw of a profile the last time it called.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// `adult`, `kids` or `guest`; empty is an account with no profile (treated as an adult).
    pub kind: String,
    /// When, in seconds since 1970.
    pub at: i64,
}

/// The profiles seen calling.
#[derive(Default)]
pub struct Profiles(Mutex<HashMap<i64, Seen>>);

impl Profiles {
    /// Notes who called, and when.
    pub fn note(&self, who: &Who, now_s: i64) {
        if who.id > 0 {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(who.id, Seen { kind: who.profile.clone(), at: now_s });
        }
    }

    /// Notes a profile's kind and last visit directly (a test's, or what a scan of accounts found).
    #[cfg(test)]
    pub fn set(&self, id: i64, kind: &str, at: i64) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(id, Seen { kind: kind.to_string(), at });
    }

    /// What is known of a profile, if anything.
    pub fn get(&self, id: i64) -> Option<Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(&id).cloned()
    }

    /// Forgets a profile (its account went).
    pub fn forget(&self, id: i64) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
    }
}
