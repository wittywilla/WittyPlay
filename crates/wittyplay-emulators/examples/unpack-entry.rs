// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `unpack-entry <kind> <archive> <folder> <entry>`: opens a download into an empty folder with the
//! same code that installs an emulator, so `scripts/pin-native.mjs` hashes exactly the file the
//! installer would put there. A disk image is not opened here: only a Mac can, and the script does.

use std::path::Path;
use std::process::ExitCode;

use wittyplay_emulators::install::DEFAULT_MAX_UNPACKED;
use wittyplay_emulators::unpack::unpack;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [kind, archive, folder, entry] = args.as_slice() else {
        eprintln!("usage: unpack-entry <kind> <archive> <folder> <entry>");
        return ExitCode::from(2);
    };
    let size = std::fs::metadata(archive).map(|m| i64::try_from(m.len()).unwrap_or(i64::MAX)).unwrap_or(0);
    match unpack(kind, Path::new(archive), size, Path::new(folder), entry, DEFAULT_MAX_UNPACKED) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
