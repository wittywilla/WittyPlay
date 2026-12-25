// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The errors this crate gives, worded for the people who read them.

/// An error from this crate. Its text is what a page shows.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The download's hash is a placeholder and placeholders aren't allowed.
    #[error(
        "nobody has checked this emulator's download yet (its hash is a placeholder), so it can't be installed; a developer can allow it for testing"
    )]
    Placeholder,
    /// The emulator's licence forbids commercial use.
    #[error("this emulator's license forbids commercial use, so WittyPlay doesn't offer it for download")]
    NonCommercial,
    /// There's no download for the platform.
    #[error("there's no download of this emulator for this platform; its container image may still run it")]
    NoArtifact,
    /// The download's hash isn't the pinned one.
    #[error(
        "This emulator changed at its source, and the new version hasn't been checked yet. Nothing was installed. Try again after the next update of WittyPlay."
    )]
    Hash {
        /// The pinned hash.
        expected: String,
        /// The hash of what arrived.
        got: String,
    },
    /// A download or an unpacked tree over its limit.
    #[error("the download is larger than any emulator's should be")]
    TooLarge,
    /// The emulator is being installed or removed already.
    #[error("this emulator is already being installed")]
    Busy,
    /// A `tar.xz` that can't be opened.
    #[error("tar.xz archives can't be opened by this version")]
    Xz,
    /// The emulator isn't installed.
    #[error("that emulator isn't installed")]
    NotInstalled,
    /// The emulator is installed by hand only.
    #[error("this emulator is never downloaded: install it yourself from its own project and add it in Settings, Standalone emulators")]
    Manual,
    /// A download address on no list.
    #[error("that address isn't an approved download host: {0}")]
    Host(String),
    /// Someone setting what only an administrator may.
    #[error("only an administrator can change {label}")]
    Scope {
        /// The setting's label.
        label: String,
    },
    /// An error from unpacking an archive.
    #[error("unpacking {name}: {source}")]
    Unpack {
        /// The emulator's name.
        name: String,
        /// What went wrong.
        source: Box<Error>,
    },
    /// The install was cancelled.
    #[error("the install was canceled")]
    Cancelled,
    /// An error from the settings files.
    #[error("{0}")]
    Config(#[from] crate::configfile::Error),
    /// A disk error.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Anything else, in words.
    #[error("{0}")]
    Msg(String),
}

impl Error {
    /// An error that is only words.
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Msg(s.into())
    }

    /// The error under any `unpacking ...` wrapper, for telling kinds apart.
    pub fn root(&self) -> &Error {
        match self {
            Error::Unpack { source, .. } => source.root(),
            other => other,
        }
    }
}

/// This crate's result.
pub type Result<T> = std::result::Result<T, Error>;
