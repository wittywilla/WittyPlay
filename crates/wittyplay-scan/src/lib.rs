//! What a scan of a games library finds (module API 5, `scan.identify`): the server walks the
//! library's folders and sends WittyPlay every file; this decides which are games, for which
//! console, and which files are one game (a sheet and its tracks, the discs of a set, copies of
//! one file, versions of one game). See `docs/GAMING.md` in the server.
//!
//! ROM files are only listed here, never opened beyond a look at their headers and at which files
//! an archive, `.cue` or `.m3u` names. Archives are only read in a worker process.
//!
//! Under API 7 the module crate calls this from its `identify` hook ([`Scan::begin`],
//! [`Scan::add`], [`Scan::finish`]) and from its `describe` hook ([`store::detection`],
//! [`store::listed_item`], [`store::entry`]).

#![deny(unsafe_code)]

pub mod detect;
mod gopath;
mod index;
pub mod names;
mod scan;
mod sets;
pub mod store;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

pub use detect::{ConsoleTable, GameVerdict, consoles, fresh_consoles};
pub use names::{clean_name, name_key, parse_game_name, search_title, sort_title};
pub use scan::{DECRYPTED_COPY_PLAYS, Report, Scan, problem_text};

#[cfg(test)]
mod tests;

/// A file the server's walk found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanFile {
    /// Where it is.
    pub path: String,
    /// The folder of the library it was found under.
    pub root: String,
    /// Its size.
    pub size: i64,
    /// When it changed, as seconds since 1970.
    pub mtime: i64,
}

/// The library a scan is of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanLibrary {
    /// The server's id for it.
    pub id: i64,
    /// The console it's held to, or "" for any.
    pub facet: String,
    /// Its folders.
    pub paths: Vec<String>,
}

/// A game, as the server lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanItem {
    /// Always `game`.
    pub kind: String,
    /// Its files: every disc's, for a game on several.
    pub files: Vec<String>,
    /// The size of its first file.
    pub size: i64,
    /// When the first file changed.
    pub mtime: i64,
    /// What the file's name makes of its title.
    pub title: String,
    /// Region and revision, from the name.
    pub tagline: String,
    /// The title without a leading article.
    pub sort_title: String,
    /// The file's extension, without the dot.
    pub container: String,
    /// `console`, with the console's id.
    pub facets: HashMap<String, String>,
    /// The path of the game this is another version of, or "".
    pub version_of: String,
    /// Which version it is, when it's under another.
    pub version_label: String,
}

/// What a scan answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanIdentified {
    /// The games.
    pub items: Vec<ScanItem>,
    /// What came of the scan, in a sentence for the activity panel.
    pub result: String,
}

/// What can stop a scan or a question about one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    /// Stopped by [`Cancel`].
    Cancelled,
    /// No such line on the review list, or no such game.
    NotFound,
    /// The database said no.
    Store(String),
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::Cancelled => f.write_str("context canceled"),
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

/// Stops a scan between files. Clones share one flag.
#[derive(Debug, Clone)]
pub struct Cancel(Arc<CancelState>);

#[derive(Debug)]
struct CancelState {
    flag: AtomicBool,
    /// Questions left to answer "no" to before the answer turns to "yes"; negative for never.
    left: AtomicI64,
}

impl Default for Cancel {
    fn default() -> Cancel {
        Cancel(Arc::new(CancelState { flag: AtomicBool::new(false), left: AtomicI64::new(-1) }))
    }
}

impl Cancel {
    /// A flag not yet set.
    pub fn new() -> Cancel {
        Cancel::default()
    }

    /// A flag that sets itself once it has been asked `n` times whether it is: for trying a stop
    /// partway through a scan.
    pub fn after(n: i64) -> Cancel {
        let c = Cancel::default();
        c.0.left.store(n, Ordering::SeqCst);
        c
    }

    /// Sets the flag.
    pub fn cancel(&self) {
        self.0.flag.store(true, Ordering::SeqCst);
    }

    /// Whether it's been set.
    pub fn is_cancelled(&self) -> bool {
        if self.0.flag.load(Ordering::SeqCst) {
            return true;
        }
        if self.0.left.load(Ordering::SeqCst) >= 0 && self.0.left.fetch_sub(1, Ordering::SeqCst) <= 0 {
            self.0.flag.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }
}
