// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! OpenGL on a Mac: a CGL context with no window, drawn by the Mac's own graphics processor (on
//! Apple silicon, OpenGL is carried out through Metal). macOS stops at OpenGL 4.1 core, and has no
//! OpenGL ES, so a core asking for more says so instead of failing later.

use super::{GlPlatform, GlRequest};
use crate::error::Error;
use crate::ffi::{Lib, addr_mut, call};

const OPENGL_FRAMEWORK: &str = "/System/Library/Frameworks/OpenGL.framework/OpenGL";

// CGL's pixel format attributes, from CGLTypes.h.
const CGL_PFA_COLOR_SIZE: i32 = 8;
const CGL_PFA_ALPHA_SIZE: i32 = 11;
const CGL_PFA_DEPTH_SIZE: i32 = 12;
const CGL_PFA_STENCIL_SIZE: i32 = 13;
const CGL_PFA_NO_RECOVERY: i32 = 72;
const CGL_PFA_ACCELERATED: i32 = 73;
/// A second card that isn't driving a display may be used.
const CGL_PFA_ALLOW_OFFLINE: i32 = 96;
const CGL_PFA_OPENGL_PROFILE: i32 = 99;
/// OpenGL 2.1.
pub(crate) const CGL_PROFILE_LEGACY: i32 = 0x1000;
/// The newest core profile: 4.1 on every Mac that has one.
pub(crate) const CGL_PROFILE_GL4_CORE: i32 = 0x4100;
const MAC_MAX_MAJOR: i32 = 4;
const MAC_MAX_MINOR: i32 = 1;

struct CglPlatform {
    lib: &'static Lib,
    ctx: usize,
    set_current: usize,
    destroy_ctx: usize,
}

/// Whether a context can be made is found out when one is.
pub(crate) fn gl_unavailable() -> Result<(), Error> {
    Ok(())
}

/// The profile for what a core asked for, or why it can't have one here.
pub(crate) fn cgl_profile(req: GlRequest) -> Result<i32, Error> {
    if req.es {
        return Err(Error::no_gpu("this core asks for OpenGL ES, which macOS doesn't have"));
    }
    if req.major > MAC_MAX_MAJOR || (req.major == MAC_MAX_MAJOR && req.minor > MAC_MAX_MINOR) {
        return Err(Error::no_gpu(format!(
            "this core asks for OpenGL {}.{}, and macOS stops at {MAC_MAX_MAJOR}.{MAC_MAX_MINOR}",
            req.major, req.minor
        )));
    }
    if req.core || req.major >= 3 {
        // A compatibility profile above 2.1 doesn't exist on a Mac; the core one is the nearest.
        return Ok(CGL_PROFILE_GL4_CORE);
    }
    Ok(CGL_PROFILE_LEGACY)
}

pub(crate) fn new_gl_platform(req: GlRequest) -> Result<Box<dyn GlPlatform>, Error> {
    let profile = cgl_profile(req)?;
    // Kept for the life of the process, as the core may use the same library.
    let lib: &'static Lib =
        Box::leak(Box::new(Lib::open_global(OPENGL_FRAMEWORK).map_err(|e| Error::no_gpu(format!("OpenGL can't be opened here: {e}")))?));
    let sym = |name: &str| lib.sym(name).ok_or_else(|| Error::no_gpu(format!("OpenGL here has no {name}")));
    let choose = sym("CGLChoosePixelFormat")?;
    let create = sym("CGLCreateContext")?;
    let destroy_pix = sym("CGLDestroyPixelFormat")?;
    let set_current = sym("CGLSetCurrentContext")?;
    let destroy_ctx = sym("CGLDestroyContext")?;
    // A graphics processor, never Apple's software renderer: that's far too slow to play on.
    let mut attribs: [i32; 14] = [
        CGL_PFA_OPENGL_PROFILE,
        profile,
        CGL_PFA_ACCELERATED,
        CGL_PFA_NO_RECOVERY,
        CGL_PFA_ALLOW_OFFLINE,
        CGL_PFA_COLOR_SIZE,
        24,
        CGL_PFA_ALPHA_SIZE,
        8,
        CGL_PFA_DEPTH_SIZE,
        24,
        CGL_PFA_STENCIL_SIZE,
        8,
        0,
    ];
    let mut pix = 0usize;
    let mut n = 0i32;
    // SAFETY: CGL's functions, called as its headers say, with room for what they write.
    let e = unsafe { call(choose, &[attribs.as_mut_ptr() as usize, addr_mut(&mut pix), addr_mut(&mut n)]) } as i32;
    if e != 0 || pix == 0 {
        return Err(Error::no_gpu(format!("no accelerated OpenGL pixel format (CGL error {e})")));
    }
    let mut ctx = 0usize;
    // SAFETY: as above.
    let e = unsafe {
        let e = call(create, &[pix, 0, addr_mut(&mut ctx)]) as i32;
        call(destroy_pix, &[pix]);
        e
    };
    if e != 0 || ctx == 0 {
        return Err(Error::no_gpu(format!("OpenGL wouldn't make a context (CGL error {e})")));
    }
    let mut p = CglPlatform { lib, ctx, set_current, destroy_ctx };
    if !p.make_current() {
        p.destroy();
        return Err(Error::other("the OpenGL context couldn't be made current"));
    }
    Ok(Box::new(p))
}

pub(crate) fn prepare_gpu() {}

impl GlPlatform for CglPlatform {
    fn proc(&self, name: &str) -> usize {
        self.lib.sym(name).unwrap_or(0)
    }

    fn make_current(&self) -> bool {
        // SAFETY: `CGLSetCurrentContext(ctx)`.
        unsafe { call(self.set_current, &[self.ctx]) as i32 == 0 }
    }

    fn destroy(&mut self) {
        if self.ctx != 0 {
            // SAFETY: CGL's functions, on a context this made.
            unsafe {
                call(self.set_current, &[0]);
                call(self.destroy_ctx, &[self.ctx]);
            }
            self.ctx = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each kind of request gets on a Mac: 4.1 core for anything modern, 2.1 for old
    /// compatibility requests, and a plain "no usable graphics card" for what macOS can't give.
    #[test]
    fn what_a_mac_gives_a_core_that_asks() {
        let r = |major, minor, core, es| GlRequest { major, minor, core, es, debug: false };
        let cases = [
            (r(3, 3, true, false), Some(CGL_PROFILE_GL4_CORE)),  // a handheld console's core
            (r(3, 2, true, false), Some(CGL_PROFILE_GL4_CORE)),  // a sixth-generation console's core
            (r(4, 1, true, false), Some(CGL_PROFILE_GL4_CORE)),  // a newer handheld's core
            (r(3, 0, false, false), Some(CGL_PROFILE_GL4_CORE)), // compatibility 3.x: core is the nearest
            (r(0, 0, false, false), Some(CGL_PROFILE_LEGACY)),   // a core that didn't say
            (r(2, 1, false, false), Some(CGL_PROFILE_LEGACY)),
            (r(4, 3, true, false), None), // more than macOS has
            (r(3, 0, false, true), None), // no OpenGL ES on a Mac
        ];
        for (req, want) in cases {
            match (cgl_profile(req), want) {
                (Err(e), None) => assert!(e.is_no_gpu(), "{req:?}: {e}, want a refusal"),
                (Ok(got), Some(want)) => assert_eq!(got, want, "{req:?}"),
                (got, want) => panic!("{req:?}: {got:?}, want {want:?}"),
            }
        }
    }
}
