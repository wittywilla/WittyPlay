//! The errors a source gives, with the words a person reads.

use std::fmt;
use std::time::SystemTime;

/// The source asked us to stop for now, or the allowance we keep for it is used up. Nothing is
/// wrong with this game: ask again after `until`.
#[derive(Debug, Clone)]
pub struct RateLimited {
    /// When to ask again.
    pub until: SystemTime,
    /// Why, in the source's own words.
    pub why: String,
}

/// What can go wrong when asking a source.
#[derive(Debug, Clone)]
pub enum Error {
    /// The source answered, and doesn't know this game.
    NotFound,
    /// This source needs a key that hasn't been given.
    NotSet,
    /// The source refused the key.
    Key,
    /// The source asked us to wait.
    RateLimited(RateLimited),
    /// The call was cancelled.
    Canceled,
    /// The call ran out of time.
    DeadlineExceeded,
    /// The list hasn't been downloaded yet, and this lookup may not download it.
    Offline,
    /// A game database file wasn't one.
    BadRdb,
    /// RetroAchievements checksums aren't taken for this console.
    RaNotCovered,
    /// Anything else, in words fit to show.
    Other(String),
}

impl Error {
    /// An error with only a message.
    pub fn other(s: impl Into<String>) -> Error {
        Error::Other(s.into())
    }

    /// Says whether this is "the source doesn't know this game".
    pub fn is_not_found(&self) -> bool {
        matches!(self, Error::NotFound)
    }

    /// Says whether this is a key problem (not given, or refused).
    pub fn is_key(&self) -> bool {
        matches!(self, Error::Key | Error::NotSet)
    }

    /// Says whether the call was cancelled or ran out of time.
    pub fn is_context(&self) -> bool {
        matches!(self, Error::Canceled | Error::DeadlineExceeded)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => f.write_str("not known to this source"),
            Error::NotSet => f.write_str("this source needs a key"),
            Error::Key => f.write_str("the key was not accepted"),
            Error::RateLimited(r) => write!(f, "rate limited: {}", r.why),
            Error::Canceled => f.write_str("context canceled"),
            Error::DeadlineExceeded => f.write_str("context deadline exceeded"),
            Error::Offline => f.write_str("the list hasn't been downloaded yet"),
            Error::BadRdb => f.write_str("not a game database file"),
            Error::RaNotCovered => f.write_str("RetroAchievements checksums aren't taken for this console"),
            Error::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::Other(e.to_string())
    }
}

/// The result of asking a source.
pub type Result<T> = std::result::Result<T, Error>;
