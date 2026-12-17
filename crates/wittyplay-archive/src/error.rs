// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Why an archive can't be used, in words for the owner.

use std::fmt;
use std::io;

/// One of the reasons an archive can't be used. The `code` stays the same across the pipe from
/// the worker, and into the scan's report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveError {
    /// A short word that doesn't change: `encrypted`, `unsafe`, `toobig`, `toomany`, `damaged`,
    /// `method`, `nospace` or `unavailable`.
    pub code: &'static str,
    /// The words for the owner.
    pub msg: &'static str,
}

/// A password protects the archive.
pub const ERR_ENCRYPTED: ArchiveError = ArchiveError {
    code: "encrypted",
    msg: "This archive is protected by a password, and this server doesn't open those. Unpack it yourself and put the game in the folder.",
};
/// A name leaves the archive's own folder.
pub const ERR_UNSAFE: ArchiveError =
    ArchiveError { code: "unsafe", msg: "This archive tries to put files outside its own folder, so it was refused." };
/// It unpacks to far more than a game.
pub const ERR_TOO_BIG: ArchiveError =
    ArchiveError { code: "toobig", msg: "This archive unpacks to far more than a game should, so it was refused." };
/// It holds too many files.
pub const ERR_TOO_MANY: ArchiveError =
    ArchiveError { code: "toomany", msg: "This archive holds too many files to be a game, so it was refused." };
/// It can't be read, or isn't what its name says.
pub const ERR_DAMAGED: ArchiveError =
    ArchiveError { code: "damaged", msg: "This archive is damaged or isn't the kind of file its name says." };
/// Its compression isn't one this reads.
pub const ERR_METHOD: ArchiveError = ArchiveError {
    code: "method",
    msg: "This archive uses a kind of compression this server can't read. Unpack it yourself and put the game in the folder.",
};
/// The disk is too full to unpack it.
pub const ERR_NO_SPACE: ArchiveError = ArchiveError { code: "nospace", msg: "There isn't enough free disk space to unpack this game." };
/// The file couldn't be opened.
pub const ERR_UNAVAILABLE: ArchiveError = ArchiveError { code: "unavailable", msg: "This archive couldn't be read." };

const BY_CODE: [ArchiveError; 8] =
    [ERR_ENCRYPTED, ERR_UNSAFE, ERR_TOO_BIG, ERR_TOO_MANY, ERR_DAMAGED, ERR_METHOD, ERR_NO_SPACE, ERR_UNAVAILABLE];

/// Everything that can go wrong in this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// One of the eight reasons above.
    Archive(ArchiveError),
    /// Nothing in the archive is a game for this console (the Go `ErrNoGame`).
    NoGame,
    /// The worker process stopped. It counts as damage, since that's the likely reason and it's
    /// all the owner can act on, but it isn't an answer about the file: it could be a busy
    /// machine. See [`Error::transient`].
    WorkerGone,
    /// The caller gave up (the Go `context.Canceled`).
    Cancelled,
    /// Something else, in words for the owner (the cache's own messages, a failed file call).
    Message(String),
}

impl Error {
    /// Which of the eight errors this is: its code, or `""` for any other (the Go `CodeOf`). A
    /// worker that stopped is `damaged`.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Archive(a) => a.code,
            Error::WorkerGone => ERR_DAMAGED.code,
            _ => "",
        }
    }

    /// Whether this is that error (the Go `errors.Is`). A worker that stopped is damage.
    pub fn is(&self, e: &ArchiveError) -> bool {
        self.code() == e.code
    }

    /// Says an error isn't a lasting fact about the archive, and is worth trying again at the next
    /// scan (the Go `Transient`).
    pub fn transient(&self) -> bool {
        matches!(self, Error::WorkerGone | Error::Archive(ERR_UNAVAILABLE))
    }

    /// The error that goes with a code from the worker; anything unknown is `unavailable`.
    pub fn from_code(code: &str) -> Error {
        BY_CODE.iter().find(|e| e.code == code).map_or(Error::Archive(ERR_UNAVAILABLE), |e| Error::Archive(*e))
    }

    pub(crate) fn msg(s: impl Into<String>) -> Error {
        Error::Message(s.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Archive(a) => f.write_str(a.msg),
            Error::NoGame => f.write_str("this archive holds no game for this console"),
            Error::WorkerGone => write!(f, "{} (its reader stopped)", ERR_DAMAGED.msg),
            Error::Cancelled => f.write_str("the operation was cancelled"),
            Error::Message(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<ArchiveError> for Error {
    fn from(e: ArchiveError) -> Self {
        Error::Archive(e)
    }
}

/// A decoder's error becomes one of ours. Its own words mean nothing to the owner, and may quote
/// the hostile file.
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        if let Some(inner) = e.get_ref().and_then(|i| i.downcast_ref::<Error>()) {
            return inner.clone();
        }
        match e.kind() {
            io::ErrorKind::StorageFull => Error::Archive(ERR_NO_SPACE),
            io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound => Error::Archive(ERR_UNAVAILABLE),
            _ => Error::Archive(ERR_DAMAGED),
        }
    }
}

impl From<Error> for io::Error {
    fn from(e: Error) -> Self {
        io::Error::other(e)
    }
}

/// Short for results in this crate.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    /// The worker's own errors don't leak its words.
    #[test]
    fn errors_answer_only_with_codes() {
        let io = Error::from(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        assert_eq!(io.code(), ERR_DAMAGED.code);
        // A worker that stopped says nothing lasting about the file; a damaged file does.
        assert!(Error::WorkerGone.transient() && Error::WorkerGone.is(&ERR_DAMAGED) && Error::WorkerGone.code() == ERR_DAMAGED.code);
        assert!(!Error::Archive(ERR_DAMAGED).transient());
        assert_eq!(Error::from_code("nonsense"), Error::Archive(ERR_UNAVAILABLE));
        assert_eq!(Error::from_code(ERR_ENCRYPTED.code), Error::Archive(ERR_ENCRYPTED));
    }
}
