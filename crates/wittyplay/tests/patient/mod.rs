// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A host that gives the module longer to start than a server does: a busy computer starts it slowly, which is nothing
//! these tests are about.

use std::time::Duration;
use witty_host::Options;

pub fn patient(mut o: Options) -> Options {
    o.adjust = |p| p.start = Duration::from_secs(120);
    o
}
