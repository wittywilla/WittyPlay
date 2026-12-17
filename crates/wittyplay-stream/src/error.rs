// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The errors a caller shows to people. The words are the Go ones.

/// What can go wrong running a game.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// As many games as the server allows are running.
    #[error("this server is already running as many games as it allows; stop one first")]
    Busy,
    /// As many games on the graphics card as the server allows are running.
    #[error(
        "The graphics card is already running as many games as this server allows; stop one first, or raise the limit in Settings, Consoles & cores"
    )]
    GpuBusy,
    /// The game has ended.
    #[error("the game has stopped")]
    Stopped,
    /// The game was stopped while it loaded, by another being started or by the server closing. No
    /// other core gets a turn, and nothing's wrong with this one.
    #[error("this game was stopped before it finished loading")]
    Replaced,
    /// A runner that ended by itself; the text says why, in plain words.
    #[error("{0}")]
    RunnerDied(String),
    /// A save slot that doesn't exist.
    #[error("there is no such save slot")]
    NoSlot,
    /// The core didn't offer that kind of controller for that port.
    #[error("this game has no such kind of controller")]
    NoDevice,
    /// This game's saves have reached their limit.
    #[error("this game's saved states have used all the space they may; delete some first")]
    SaveFull,
    /// A save's name over the limit.
    #[error("a save's name is at most 80 characters")]
    SlotNameTooLong,
    /// Nothing here can draw this game; said to the person as it is, and never counted against the
    /// core, which plays its other games.
    #[error("{0}")]
    NoPicture(String),
    /// Anything else, in words for a person.
    #[error("{0}")]
    Msg(String),
}

impl Error {
    /// An error made of words.
    pub fn msg(text: impl Into<String>) -> Error {
        Error::Msg(text.into())
    }

    /// Whether this is the runner ending by itself.
    pub fn is_runner_died(&self) -> bool {
        matches!(self, Error::RunnerDied(_))
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::Msg(e.to_string())
    }
}
