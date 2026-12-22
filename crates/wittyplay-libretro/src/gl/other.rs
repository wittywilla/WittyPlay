// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! This runner makes OpenGL contexts on Windows, Linux and macOS only.

use super::{GlPlatform, GlRequest};
use crate::error::Error;

fn no_gl_here() -> Error {
    Error::no_gpu("hardware-rendered games run on Windows, Linux and macOS servers")
}

pub(crate) fn new_gl_platform(_req: GlRequest) -> Result<Box<dyn GlPlatform>, Error> {
    Err(no_gl_here())
}

/// Says why no core can have a context here, whatever it asks for.
pub(crate) fn gl_unavailable() -> Result<(), Error> {
    Err(no_gl_here())
}

pub(crate) fn prepare_gpu() {}
