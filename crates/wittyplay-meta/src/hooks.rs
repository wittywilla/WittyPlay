//! What working out a game's identity borrows from WittyPlay's game identification
//! (`wittyplay-gameid`). The Go set these from outside so that the package needn't depend on it;
//! here they are the same calls, kept as a pair of functions so that a caller can still replace
//! them.

use std::io;
use std::sync::RwLock;

type PlayedFn = Box<dyn Fn(&str) -> bool + Send + Sync>;
type SniffFn = Box<dyn Fn(&dyn wittyplay_gameid::ReadAt, i64) -> (String, String) + Send + Sync>;

static PLAYED: RwLock<Option<PlayedFn>> = RwLock::new(None);
static SNIFF: RwLock<Option<SniffFn>> = RwLock::new(None);

/// Replaces [`played`]. `None` puts the default back.
pub fn set_played(f: Option<PlayedFn>) {
    *PLAYED.write().unwrap_or_else(|e| e.into_inner()) = f;
}

/// Replaces [`sniff_serial`]. `None` puts the default back.
pub fn set_sniff_serial(f: Option<SniffFn>) {
    *SNIFF.write().unwrap_or_else(|e| e.into_inner()) = f;
}

/// Says an archive entry's name is a plain dump or a prerelease (beta, demo): what would be played,
/// rather than a hack, a translation or a bad dump.
pub fn played(name: &str) -> bool {
    if let Some(f) = PLAYED.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return f(name);
    }
    wittyplay_gameid::quality_of(name) <= wittyplay_gameid::Quality::Prerelease
}

/// Reads the console and product code a Wii U, PS3 or Xbox disc says it is, in the form the
/// libretro lists use.
pub fn sniff_serial(r: &dyn wittyplay_gameid::ReadAt, size: i64) -> (String, String) {
    if let Some(f) = SNIFF.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return f(r, size);
    }
    let f = wittyplay_gameid::sniff(r, size);
    (f.console, f.serial)
}

#[allow(dead_code)]
fn _io(_: io::Error) {}
