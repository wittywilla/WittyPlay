//! What a scan of a games library finds: the server sends the library's files a folder at a time
//! ([`Scan::folder`]), and this decides which are games, for which console, and which files are one
//! game (a sheet and its tracks, the discs of a set, copies of one file, versions of one game).
//!
//! A file is read only when it's new or has changed, a piece at a time, through [`Source`]: its
//! headers, and which files a `.cue` or `.m3u` names. Archives are only read in a worker process,
//! from a copy.

#![deny(unsafe_code)]

pub mod detect;
mod folder;
mod gopath;
pub mod names;
mod sets;
pub mod store;

pub use detect::{ConsoleTable, GameVerdict, consoles, fresh_consoles};
pub use folder::{Claim, DECRYPTED_COPY_PLAYS, MOST_FILES, PIECE, Scan, ScanFile, ScanLibrary, Source, problem_text};
pub use names::{clean_name, name_key, parse_game_name, search_title, sort_title};

#[cfg(test)]
mod tests;

/// What can go wrong with a scan or a question about one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    /// No such line on the review list, or no such game.
    NotFound,
    /// The database said no.
    Store(String),
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::NotFound => f.write_str("not found"),
            ScanError::Store(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for ScanError {}

impl From<rusqlite::Error> for ScanError {
    fn from(e: rusqlite::Error) -> ScanError {
        ScanError::Store(e.to_string())
    }
}
