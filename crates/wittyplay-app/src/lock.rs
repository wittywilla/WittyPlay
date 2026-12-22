// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One running copy at a time: the first copy holds a lock on a file in the app's folder until it
//! ends. The system lets go of it when the program ends, however it ends, so a crash leaves nothing
//! to clean up.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io::Write,
    path::Path,
};

/// The file in the app's folder.
pub const FILE: &str = "running.lock";

/// The lock. It is let go when this is dropped.
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

/// Why the lock wasn't taken.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    /// Another copy is running.
    #[error("WittyPlay is already running")]
    Running,
    /// The file or its folder can't be used.
    #[error("the lock file can't be used: {0}")]
    Io(#[from] std::io::Error),
}

impl Lock {
    /// Takes the lock in `dir`, or says another copy holds it.
    pub fn take(dir: &Path) -> Result<Self, Refused> {
        std::fs::create_dir_all(dir)?;
        let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(FILE))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Refused::Running),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
        // Only for a person who looks: who holds it.
        file.set_len(0)?;
        writeln!(file, "{}", std::process::id())?;
        Ok(Self { _file: file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second copy is refused while the first runs, and may run once it has ended.
    #[test]
    fn one_copy_at_a_time() {
        let t = tempfile::tempdir().unwrap();
        let first = Lock::take(t.path()).unwrap();
        assert!(matches!(Lock::take(t.path()), Err(Refused::Running)));
        drop(first);
        assert!(Lock::take(t.path()).is_ok());
    }
}
