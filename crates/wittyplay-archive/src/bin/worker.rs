// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A program that is only the archive worker, for hosts that can't call `worker_main` themselves
//! and for the tests: `wittyplay_archive::set_worker_program` points at it.

fn main() {
    wittyplay_archive::worker_main();
    eprintln!("this program is the archive worker; it is started by wittyplay-archive");
    std::process::exit(2);
}
