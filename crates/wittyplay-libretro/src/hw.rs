// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Hardware rendering: a core that draws with a graphics card asks for a context, draws into a
//! framebuffer we made, and passes the marker below instead of pixels. The frame is then read back
//! and goes the same way as any other.

use crate::core::{Inner, cur};
use crate::error::Error;
use crate::ffi::{c_string, call, ccall};
use crate::gl::{self, GL_VENDOR, GL_VERSION, GlOut, GlRequest};
use crate::vk::{self, VkOut};
use std::ffi::{c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// `RETRO_HW_FRAME_BUFFER_VALID`, the marker in place of pixels.
pub(crate) const HW_FRAME_VALID: usize = usize::MAX;

// The libretro context types.
pub(crate) const HW_OPENGL: i32 = 1;
pub(crate) const HW_GLES2: i32 = 2;
pub(crate) const HW_OPENGL_CORE: i32 = 3;
pub(crate) const HW_GLES3: i32 = 4;
pub(crate) const HW_GLES_VERSION: i32 = 5;
pub(crate) const HW_VULKAN: i32 = 6;
#[cfg(test)]
pub(crate) const HW_D3D11: i32 = 7;

/// `retro_hw_render_callback`.
#[repr(C)]
pub(crate) struct HwRenderC {
    pub context_type: i32,
    pub context_reset: usize,
    pub get_current_framebuffer: usize,
    pub get_proc_address: usize,
    pub depth: bool,
    pub stencil: bool,
    pub bottom_left_origin: bool,
    pub version_major: u32,
    pub version_minor: u32,
    pub cache_context: bool,
    pub context_destroy: usize,
    pub debug_context: bool,
}

/// What a core asked for and what was made for it.
pub(crate) struct HwState {
    /// The core's own struct.
    pub req: *mut HwRenderC,
    pub reset: usize,
    pub destroy: usize,
    pub gl: Option<Box<GlOut>>,
    /// A Vulkan context instead of `gl`.
    pub vk: Option<Arc<VkOut>>,
}

/// Lets a core have a Vulkan context, where this machine has a card that can make one. It's set by
/// the runner's `-vulkan`, which the server gives cores whose Vulkan renderer is known to do
/// better here than OpenGL. Elsewhere they keep OpenGL, as before.
static VULKAN_ALLOWED: AtomicBool = AtomicBool::new(false);

/// Lets cores draw with Vulkan.
pub fn allow_vulkan() {
    VULKAN_ALLOWED.store(true, Ordering::Relaxed);
}

/// Says whether a core asking for Vulkan gets it here, or why not.
pub(crate) fn vulkan_offered() -> Result<(), Error> {
    if !VULKAN_ALLOWED.load(Ordering::Relaxed) {
        return Err(Error::other("Vulkan isn't offered to this core"));
    }
    vk::vk_usable()
}

impl Inner {
    /// Takes a core's request for a hardware context.
    ///
    /// # Safety
    /// `data` is the core's `retro_hw_render_callback`, which it keeps.
    pub(crate) unsafe fn set_hw_render(&mut self, data: *mut c_void) -> bool {
        let req = data as *mut HwRenderC;
        if req.is_null() {
            return false;
        }
        // SAFETY: the core's structure.
        let (kind, reset, destroy) = unsafe { ((*req).context_type, (*req).context_reset, (*req).context_destroy) };
        match kind {
            HW_OPENGL | HW_OPENGL_CORE | HW_GLES2 | HW_GLES3 | HW_GLES_VERSION => {}
            HW_VULKAN => {
                // Refused where no card can make a device, so a core goes on to OpenGL (some try it
                // next) rather than load expecting a context that never comes.
                if let Err(why) = vulkan_offered() {
                    self.hw_refused = true;
                    self.logf(2, &format!("Vulkan: {why}"));
                    return false;
                }
                self.hw = Some(HwState { req, reset, destroy, gl: None, vk: None });
                return true;
            }
            _ => {
                self.hw_refused = true;
                self.logf(2, &format!("this runner can't offer hardware context type {kind}"));
                return false;
            }
        }
        // Where no context can be made at all, saying so now lets a core that has a software
        // renderer of its own fall back to it, and one that hasn't stop loading cleanly, rather
        // than load expecting a context that never comes.
        if let Err(why) = gl::gl_unavailable() {
            self.hw_refused = true;
            self.logf(2, &why.to_string());
            return false;
        }
        self.hw = Some(HwState { req, reset, destroy, gl: None, vk: None });
        // SAFETY: the core's structure; these are the callbacks it asked to be given.
        unsafe {
            (*req).get_current_framebuffer = on_get_framebuffer as *const () as usize;
            (*req).get_proc_address = on_get_proc as *const () as usize;
        }
        true
    }

    /// Makes the context once the game has loaded, which is when a core has said what it needs, and
    /// tells the core it can start drawing.
    ///
    /// # Safety
    /// `c` is the core's state, with no reference to it kept by the caller across this call.
    pub(crate) unsafe fn start_hw(c: *mut Inner, max_w: i32, max_h: i32) -> Result<(), Error> {
        // SAFETY: a short step, ended before the core is called.
        let (req, reset, neg) = {
            let s = unsafe { &mut *c };
            let Some(hw) = s.hw.as_ref() else { return Ok(()) };
            // SAFETY: the core's structure.
            let r = unsafe { &*hw.req };
            let neg = if s.vk_neg.is_null() { None } else { Some(unsafe { *s.vk_neg }) };
            ((r.context_type, r.version_major, r.version_minor, r.debug_context, r.depth, r.stencil, r.bottom_left_origin), hw.reset, neg)
        };
        let (kind, major, minor, debug, depth, stencil, flip) = req;
        if kind == HW_VULKAN {
            let v = vk::new_vk_out(neg)?;
            let name = v.renderer.clone();
            // SAFETY: as above.
            let s = unsafe { &mut *c };
            if let Some(hw) = s.hw.as_mut() {
                hw.vk = Some(v);
            }
            s.logf(2, &format!("drawing with {name}"));
            if reset != 0 {
                // SAFETY: the core's context reset callback.
                unsafe { ccall(reset, &[]) };
            }
            return Ok(());
        }
        let mut gr = GlRequest { major: major as i32, minor: minor as i32, debug, core: false, es: false };
        match kind {
            HW_OPENGL_CORE => gr.core = true,
            HW_GLES2 => {
                gr.es = true;
                gr.major = 2;
                gr.minor = 0;
            }
            HW_GLES3 => {
                gr.es = true;
                gr.major = 3;
                gr.minor = 0;
            }
            HW_GLES_VERSION => gr.es = true,
            _ => {}
        }
        let mut o = GlOut::new(gr, depth, stencil, flip)?;
        if let Err(e) = o.resize(max_w, max_h) {
            o.destroy();
            return Err(e);
        }
        let name = o.renderer.clone();
        // SAFETY: as above.
        let s = unsafe { &mut *c };
        if let Some(hw) = s.hw.as_mut() {
            hw.gl = Some(Box::new(o));
        }
        s.logf(2, &format!("drawing with {name}"));
        if reset != 0 {
            // SAFETY: the core's context reset callback.
            unsafe { ccall(reset, &[]) };
        }
        Ok(())
    }

    /// Names the graphics card in use, empty for a software-rendered core.
    pub(crate) fn renderer(&self) -> String {
        match self.hw.as_ref() {
            Some(HwState { gl: Some(g), .. }) => g.renderer.clone(),
            Some(HwState { vk: Some(v), .. }) => v.renderer.clone(),
            _ => String::new(),
        }
    }

    /// Tells the core its context is going away. Unloading comes after this, and the context
    /// itself after that, because a core may still touch it.
    ///
    /// # Safety
    /// As for [`Inner::start_hw`].
    pub(crate) unsafe fn stop_core_hw(c: *mut Inner) {
        // SAFETY: a short step, ended before the core is called.
        let destroy = {
            let s = unsafe { &mut *c };
            match s.hw.as_mut() {
                Some(hw) if (hw.gl.is_some() || hw.vk.is_some()) && hw.destroy != 0 => std::mem::take(&mut hw.destroy),
                _ => 0,
            }
        };
        if destroy != 0 {
            // SAFETY: the core's context destroy callback.
            unsafe { ccall(destroy, &[]) };
        }
    }

    /// Lets go of the context.
    ///
    /// # Safety
    /// As for [`Inner::start_hw`].
    pub(crate) unsafe fn stop_hw(c: *mut Inner) {
        // SAFETY: a short step; nothing in the core is called.
        let s = unsafe { &mut *c };
        if let Some(hw) = s.hw.as_mut() {
            if let Some(mut g) = hw.gl.take() {
                g.destroy();
            }
            if let Some(v) = hw.vk.take() {
                v.destroy();
            }
        }
    }

    /// Begins bringing back a frame the core drew on the card.
    pub(crate) fn start_hw_read(&mut self, w: usize, h: usize) {
        let Some(hw) = self.hw.as_mut() else { return };
        if let Some(g) = hw.gl.as_mut() {
            g.start_read(&mut self.h, w, h);
        } else if let Some(v) = hw.vk.as_ref() {
            v.start_read(w, h);
        }
    }

    /// Hands over a frame the card has finished, waiting at most `wait`, and says whether one is
    /// still on its way.
    ///
    /// # Safety
    /// As for [`Inner::start_hw`].
    pub(crate) unsafe fn collect_hw(c: *mut Inner, wait: Duration) -> bool {
        // SAFETY: a short step; the handlers run inside it, and they don't reach the core.
        let s = unsafe { &mut *c };
        let Some(hw) = s.hw.as_mut() else { return false };
        if let Some(g) = hw.gl.as_mut() {
            return g.collect(&mut s.h, wait);
        }
        if let Some(v) = hw.vk.clone() {
            return v.collect(&mut s.h, wait);
        }
        false
    }
}

/// `retro_hw_get_current_framebuffer_t`.
pub(crate) extern "C" fn on_get_framebuffer() -> usize {
    // SAFETY: a short step; see core.rs.
    if let Some(c) = unsafe { cur() }
        && let Some(g) = c.hw.as_ref().and_then(|h| h.gl.as_ref())
    {
        return g.fbo as usize;
    }
    0
}

/// `retro_hw_get_proc_address_t`.
pub(crate) extern "C" fn on_get_proc(name: *const c_char) -> usize {
    // SAFETY: a short step; see core.rs.
    let Some(c) = (unsafe { cur() }) else { return 0 };
    if name.is_null() {
        return 0;
    }
    let Some(g) = c.hw.as_ref().and_then(|h| h.gl.as_ref()) else { return 0 };
    // SAFETY: the core's name for a function, a C string.
    g.proc_address(&unsafe { c_string(name) })
}

/// What the graphics card a game would draw with says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuInfo {
    /// The card, as its driver names it.
    pub renderer: String,
    /// The driver's maker.
    pub vendor: String,
    /// The OpenGL version and driver.
    pub version: String,
    /// Its own memory, where the driver says; 0 when it doesn't.
    pub vram_mb: i32,
    /// The card cores that draw with Vulkan get, or why there's none.
    pub vulkan: String,
}

/// Makes an OpenGL context the way a game would and describes the graphics card behind it, or says
/// why there isn't one. The context is left as it is: the runner ends as soon as it has answered,
/// and tearing the context down first raced the driver's own threads (a translation-layer driver under
/// WSL crashed the runner on half its probes, after it had answered).
pub fn probe_gpu() -> Result<GpuInfo, Error> {
    let o = GlOut::new(GlRequest { major: 3, minor: 3, core: true, es: false, debug: false }, false, false, false)?;
    let f = &o.f;
    // OpenGL's own strings first: the Vulkan probe loads another driver stack, and after it NVIDIA's answers to
    // glGetString came back empty (no vendor, no version, no video memory), so it is asked last.
    // SAFETY: the driver's own functions, called as OpenGL says.
    let (vendor, version) = unsafe { (gl::gl_string(call(f.get_string, &[GL_VENDOR])), gl::gl_string(call(f.get_string, &[GL_VERSION]))) };
    let mut info = GpuInfo { vulkan: String::new(), renderer: o.renderer.clone(), vendor, version, vram_mb: 0 };
    // NVIDIA's and AMD's extensions, in KiB; any other driver refuses the name, which only sets an
    // error, cleared here.
    let mut kb = [0i32; 4];
    // SAFETY: as above; `kb` is room for what these ask.
    unsafe {
        call(f.get_integerv, &[0x9047, kb.as_mut_ptr() as usize]); // GPU_MEMORY_INFO_DEDICATED_VIDMEM_NVX
        if call(f.get_error, &[]) == 0 && kb[0] > 0 {
            info.vram_mb = kb[0] / 1024;
        } else {
            kb = [0; 4];
            call(f.get_integerv, &[0x87FC, kb.as_mut_ptr() as usize]); // TEXTURE_FREE_MEMORY_ATI: what's free now
            if call(f.get_error, &[]) == 0 && kb[0] > 0 {
                info.vram_mb = kb[0] / 1024;
            }
        }
    }
    // Last, for the reason at the top: nothing of OpenGL's is asked after it.
    info.vulkan = match vk::vk_probe() {
        Ok(name) => name,
        Err(e) => format!("none: {e}"),
    };
    // Left as it is, on purpose: see above.
    std::mem::forget(o);
    Ok(info)
}
