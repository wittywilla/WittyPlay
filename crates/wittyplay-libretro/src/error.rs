// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Why a core, or a graphics context for one, could not be made.

/// What went wrong. The text is what the person sees, as the Go package worded it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A core needs a graphics card and there is none to use. The text after the fixed words says
    /// why, and starts with its own punctuation (`": ..."` or `" (...)"`).
    #[error("this server has no usable graphics card for this game{0}")]
    NoGpu(String),
    /// Vulkan could not be offered. The text after the fixed words starts with its own
    /// punctuation.
    #[error("no usable Vulkan device{0}")]
    NoVulkan(String),
    /// Anything else, in words.
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// [`Error::NoGpu`] with a reason after a colon.
    pub(crate) fn no_gpu(reason: impl std::fmt::Display) -> Error {
        Error::NoGpu(format!(": {reason}"))
    }

    /// [`Error::NoGpu`] with a reason in brackets.
    pub(crate) fn no_gpu_brackets(reason: impl std::fmt::Display) -> Error {
        Error::NoGpu(format!(" ({reason})"))
    }

    /// [`Error::NoVulkan`] with a reason after a colon.
    pub(crate) fn no_vulkan(reason: impl std::fmt::Display) -> Error {
        Error::NoVulkan(format!(": {reason}"))
    }

    /// An error that is only words.
    pub(crate) fn other(reason: impl Into<String>) -> Error {
        Error::Other(reason.into())
    }

    /// Whether this says there is no graphics card to use (`ErrNoGPU` in the Go).
    pub fn is_no_gpu(&self) -> bool {
        matches!(self, Error::NoGpu(_))
    }

    /// Whether this says Vulkan can't be offered (`ErrNoVulkan` in the Go).
    pub fn is_no_vulkan(&self) -> bool {
        matches!(self, Error::NoVulkan(_))
    }
}

impl From<Error> for wittyplay_engine::EngineError {
    fn from(e: Error) -> Self {
        wittyplay_engine::EngineError(e.to_string())
    }
}
