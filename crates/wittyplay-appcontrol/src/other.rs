// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Not Windows: there is no Smart App Control to ask.

use std::io;
use std::path::Path;

pub(crate) const CAN_VERIFY: bool = false;

pub(crate) fn state() -> &'static str {
    ""
}

pub(crate) fn verify(_path: &Path) -> io::Result<()> {
    Ok(())
}

pub(crate) fn is_policy_errno(_code: i32) -> bool {
    false
}
