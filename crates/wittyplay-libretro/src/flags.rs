// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the runner's command line turns on for the whole process.

use std::sync::atomic::{AtomicBool, Ordering};

static PROCESSOR_GL: AtomicBool = AtomicBool::new(false);
static NV12_WANTED: AtomicBool = AtomicBool::new(false);
static VK_FIXES: AtomicBool = AtomicBool::new(false);
static VK_TRACE: AtomicBool = AtomicBool::new(false);

/// Lets OpenGL drawn by the processor stand in for a graphics card.
///
/// It lets a core draw with OpenGL that the processor runs (a software rasterizer), for a server with no
/// graphics card and a core with no other way to draw: one big console core's software renderer is
/// only in its debug builds. It's set from the runner's `-processor-gl`, which the server adds only
/// then. Measured in a container with no card on a laptop processor: two console cores held 60
/// frames a second on about one and about three and a half threads. A fifth-generation console
/// core's OpenGL also kept 60, but on nearly six threads, against about one for its own software
/// renderer, so cores with a renderer of their own keep it.
pub fn allow_processor_gl() {
    PROCESSOR_GL.store(true, Ordering::Relaxed);
}

pub(crate) fn processor_gl() -> bool {
    PROCESSOR_GL.load(Ordering::Relaxed)
}

/// Asks for frames as NV12 where the card can convert them. The runner's `-nv12` sets it (on
/// unless an administrator turned "Convert frames on the graphics card" off, or a viewer needs the
/// frame stamps drawn in colour).
pub fn want_nv12(on: bool) {
    NV12_WANTED.store(on, Ordering::Relaxed);
}

pub(crate) fn nv12_wanted() -> bool {
    NV12_WANTED.load(Ordering::Relaxed)
}

/// Turns the runner's fixes for cores on or off (the runner's `-core-fixes`). Nothing in the
/// core's file is changed.
pub fn fix_cores(on: bool) {
    VK_FIXES.store(on, Ordering::Relaxed);
}

pub(crate) fn fixes_on() -> bool {
    VK_FIXES.load(Ordering::Relaxed)
}

/// Logs what a core asks of Vulkan, to the runner's error output.
pub fn trace_vulkan(on: bool) {
    VK_TRACE.store(on, Ordering::Relaxed);
}

pub(crate) fn trace_on() -> bool {
    VK_TRACE.load(Ordering::Relaxed)
}
