// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What can go wrong.

/// What can go wrong. The words are what a person sees.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Docker isn't reachable. Callers carry on with the process sandbox.
    #[error("Docker isn't available on this server")]
    Unavailable,
    /// Docker isn't reachable, and why.
    #[error("Docker isn't available on this server: {0}")]
    UnavailableBecause(String),
    /// An image without a digest. Tags move; a digest doesn't.
    #[error("the container image isn't pinned to a digest")]
    NotPinned,
    /// The concurrency limit, in the same words the process sandbox uses.
    #[error("this server is already running as many emulator containers as it allows; stop one first")]
    Busy,
    /// A session with no container.
    #[error("that session has no container")]
    NoContainer,
    /// Something else, in words for a person.
    #[error("{0}")]
    Message(String),
    /// An error with what was being done.
    #[error("{what}: {source}")]
    Context {
        /// What was being done.
        what: String,
        /// Why it failed.
        source: Box<Error>,
    },
    /// Both of two failures (a stop and then a remove).
    #[error("{0}\n{1}")]
    Both(Box<Error>, Box<Error>),
    /// A file or socket failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Error {
    /// A message error.
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Message(s.into())
    }

    /// Puts what was being done in front of an error.
    pub fn context(self, what: impl Into<String>) -> Self {
        Error::Context { what: what.into(), source: Box::new(self) }
    }

    /// Whether this is (or is made from) [`Error::Unavailable`].
    pub fn is_unavailable(&self) -> bool {
        match self {
            Error::Unavailable | Error::UnavailableBecause(_) => true,
            Error::Context { source, .. } => source.is_unavailable(),
            Error::Both(a, b) => a.is_unavailable() || b.is_unavailable(),
            _ => false,
        }
    }

    /// Whether this is (or is made from) [`Error::NotPinned`].
    pub fn is_not_pinned(&self) -> bool {
        match self {
            Error::NotPinned => true,
            Error::Context { source, .. } => source.is_not_pinned(),
            Error::Both(a, b) => a.is_not_pinned() || b.is_not_pinned(),
            _ => false,
        }
    }

    /// Joins two results' errors: both when both failed.
    pub fn join(a: Option<Error>, b: Option<Error>) -> Option<Error> {
        match (a, b) {
            (Some(a), Some(b)) => Some(Error::Both(Box::new(a), Box::new(b))),
            (a, None) => a,
            (None, b) => b,
        }
    }
}

impl From<String> for Error {
    fn from(s: String) -> Self {
        Error::Message(s)
    }
}

impl From<&str> for Error {
    fn from(s: &str) -> Self {
        Error::Message(s.to_string())
    }
}
