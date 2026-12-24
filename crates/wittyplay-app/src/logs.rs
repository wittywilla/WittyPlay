// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The app's log, `play.log` in its folder. It stays on this computer, and a long one starts anew.

use std::{
    fs::File,
    io::Write,
    path::Path,
    sync::{Mutex, PoisonError},
};

const LONGEST: u64 = 1 << 20;

struct ToFile(Mutex<File>);

impl log::Log for ToFile {
    fn enabled(&self, of: &log::Metadata<'_>) -> bool {
        let most = if of.target().starts_with("witty") { log::Level::Info } else { log::Level::Warn };
        of.level() <= most
    }

    fn log(&self, line: &log::Record<'_>) {
        if self.enabled(line.metadata()) {
            let mut file = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            // There is nobody to tell when the log itself can't be written.
            let _ = writeln!(file, "{} {}: {}", line.level(), line.target(), line.args());
        }
    }

    fn flush(&self) {}
}

/// Writes the log from now on.
pub fn keep(data: &Path) {
    let path = data.join("play.log");
    let anew = std::fs::metadata(&path).is_ok_and(|m| m.len() > LONGEST);
    let Ok(file) = File::options().create(true).write(true).append(!anew).truncate(anew).open(path) else { return };
    if log::set_boxed_logger(Box::new(ToFile(Mutex::new(file)))).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}
