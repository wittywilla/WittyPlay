// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small things the settings and page routes share: reading a JSON body.

use crate::web::Fail;
use serde::de::DeserializeOwned;

/// Reads a JSON body of at most `most` bytes; anything else is 400 with `msg` (as Go's readJSON on
/// a capped body).
pub fn read_json<T: DeserializeOwned>(b: &[u8], most: usize, msg: &str) -> Result<T, Fail> {
    if b.len() > most {
        return Err(Fail::bad(msg));
    }
    serde_json::Deserializer::from_slice(b).into_iter::<T>().next().and_then(Result::ok).ok_or_else(|| Fail::bad(msg))
}

/// 1 or 0.
pub fn bool_int(v: bool) -> i64 {
    i64::from(v)
}
