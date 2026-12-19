// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! OpenGL for cores that draw with it: the framebuffer a core draws to, and how each finished frame
//! comes back. Reading back goes through a pixel buffer with a fence, so the game thread never
//! waits for more than the drawing it has just asked for.
//!
//! The system's half of a context (a hidden window on Windows, EGL on Linux, CGL on a Mac) is in
//! the files beside this one. Every function comes from the driver at run time.

use crate::error::Error;
use crate::ffi::{addr_mut, c_string_at, call};
use crate::flags::{nv12_wanted, processor_gl};
use std::time::{Duration, Instant};
use wittyplay_engine::{FORMAT_NV12, FORMAT_XRGB8888, Handlers, frame_size};

mod nv12;
use nv12::GlNv12;

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "macos")]
use darwin as platform;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod other;
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
use other as platform;

pub(crate) use platform::{gl_unavailable, prepare_gpu};

/// The system's half of an OpenGL context: a hidden window on Windows, EGL elsewhere.
pub(crate) trait GlPlatform {
    /// The address of a function, or 0.
    fn proc(&self, name: &str) -> usize;
    /// Makes the context current on this thread.
    #[allow(dead_code)]
    fn make_current(&self) -> bool;
    /// Lets go of the context.
    fn destroy(&mut self);
}

/// The context a core asked for.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GlRequest {
    pub major: i32,
    pub minor: i32,
    pub core: bool,
    pub es: bool,
    #[allow(dead_code)]
    pub debug: bool,
}

// OpenGL names used here, from the Khronos registry.
pub(crate) const GL_FRAMEBUFFER: usize = 0x8D40;
pub(crate) const GL_READ_FRAMEBUFFER: usize = 0x8CA8;
pub(crate) const GL_READ_FRAMEBUFFER_BND: usize = 0x8CAA;
pub(crate) const GL_RENDERBUFFER: usize = 0x8D41;
pub(crate) const GL_COLOR_ATTACHMENT0: usize = 0x8CE0;
pub(crate) const GL_DEPTH_ATTACHMENT: usize = 0x8D00;
pub(crate) const GL_DEPTH_STENCIL_ATTACH: usize = 0x821A;
pub(crate) const GL_FRAMEBUFFER_DONE: usize = 0x8CD5;
pub(crate) const GL_TEXTURE_2D: usize = 0x0DE1;
pub(crate) const GL_TEXTURE_BINDING_2D: usize = 0x8069;
pub(crate) const GL_RENDERBUFFER_BND: usize = 0x8CA7;
pub(crate) const GL_FRAMEBUFFER_BND: usize = 0x8CA6;
pub(crate) const GL_RGBA: usize = 0x1908;
pub(crate) const GL_RGBA8: usize = 0x8058;
pub(crate) const GL_BGRA: usize = 0x80E1;
pub(crate) const GL_UNSIGNED_BYTE: usize = 0x1401;
pub(crate) const GL_DEPTH24_STENCIL8: usize = 0x88F0;
pub(crate) const GL_DEPTH_COMPONENT24: usize = 0x81A6;
pub(crate) const GL_TEX_MIN_FILTER: usize = 0x2801;
pub(crate) const GL_TEX_MAG_FILTER: usize = 0x2800;
pub(crate) const GL_NEAREST: usize = 0x2600;
pub(crate) const GL_PIXEL_PACK_BUFFER: usize = 0x88EB;
pub(crate) const GL_PIXEL_PACK_BND: usize = 0x88ED;
pub(crate) const GL_STREAM_READ: usize = 0x88E1;
pub(crate) const GL_MAP_READ: usize = 0x0001;
pub(crate) const GL_PACK_ALIGNMENT: usize = 0x0D05;
pub(crate) const GL_PACK_ROW_LENGTH: usize = 0x0D02;
pub(crate) const GL_PACK_SKIP_ROWS: usize = 0x0D03;
pub(crate) const GL_PACK_SKIP_PIXELS: usize = 0x0D04;
pub(crate) const GL_SYNC_GPU_DONE: usize = 0x9117;
pub(crate) const GL_TIMEOUT_EXPIRED: u32 = 0x911B;
pub(crate) const GL_WAIT_FAILED: u32 = 0x911D;
pub(crate) const GL_VENDOR: usize = 0x1F00;
pub(crate) const GL_RENDERER_NAME: usize = 0x1F01;
pub(crate) const GL_VERSION: usize = 0x1F02;

macro_rules! gl_funcs {
    ($($field:ident => $name:literal),* $(,)?) => {
        /// The OpenGL functions used here, by address.
        #[derive(Default, Clone, Copy)]
        pub(crate) struct GlFuncs {
            $(pub $field: usize,)*
        }

        impl GlFuncs {
            /// Fills the table, and fails rather than let a null pointer be called later.
            fn load(&mut self, p: &dyn GlPlatform) -> Result<(), Error> {
                $(
                    self.$field = p.proc($name);
                    if self.$field == 0 {
                        return Err(Error::no_gpu(format!("the graphics driver has no {}", $name)));
                    }
                )*
                Ok(())
            }
        }
    };
}

gl_funcs! {
    gen_framebuffers => "glGenFramebuffers",
    bind_framebuffer => "glBindFramebuffer",
    framebuffer_texture_2d => "glFramebufferTexture2D",
    framebuffer_renderbuffer => "glFramebufferRenderbuffer",
    check_framebuffer_status => "glCheckFramebufferStatus",
    delete_framebuffers => "glDeleteFramebuffers",
    gen_textures => "glGenTextures",
    bind_texture => "glBindTexture",
    tex_image_2d => "glTexImage2D",
    tex_parameteri => "glTexParameteri",
    delete_textures => "glDeleteTextures",
    gen_renderbuffers => "glGenRenderbuffers",
    bind_renderbuffer => "glBindRenderbuffer",
    renderbuffer_storage => "glRenderbufferStorage",
    delete_renderbuffers => "glDeleteRenderbuffers",
    gen_buffers => "glGenBuffers",
    bind_buffer => "glBindBuffer",
    buffer_data => "glBufferData",
    map_buffer_range => "glMapBufferRange",
    unmap_buffer => "glUnmapBuffer",
    delete_buffers => "glDeleteBuffers",
    get_buffer_sub_data => "glGetBufferSubData",
    read_pixels => "glReadPixels",
    pixel_storei => "glPixelStorei",
    fence_sync => "glFenceSync",
    client_wait_sync => "glClientWaitSync",
    delete_sync => "glDeleteSync",
    flush => "glFlush",
    get_error => "glGetError",
    get_string => "glGetString",
    get_integerv => "glGetIntegerv",
    viewport => "glViewport",
    clear => "glClear",
}

/// One frame on its way back from the graphics card.
#[derive(Default, Clone, Copy)]
struct GlRead {
    pbo: u32,
    /// Bytes allocated.
    size: usize,
    fence: usize,
    read_w: usize,
    read_h: usize,
    /// `FORMAT_XRGB8888`, or `FORMAT_NV12` when converted on the card.
    format: i32,
}

/// The largest framebuffer: what could reach the server anyway.
const MAX_FRAMEBUFFER: usize = wittyplay_ipc::MAX_DIMENSION;

/// How often a wait for the graphics card looks again. A driver's own wait can spin a whole
/// processor thread until the card is done, and on a small or busy machine that's a thread the
/// game's own threads needed.
pub(crate) const GL_POLL_STEP: Duration = Duration::from_micros(200);

/// The framebuffer a core draws to, and how each finished frame comes back.
pub(crate) struct GlOut {
    p: Option<Box<dyn GlPlatform>>,
    pub(crate) f: GlFuncs,
    flip: bool,
    depth: bool,
    stenc: bool,
    pub(crate) fbo: u32,
    pub(crate) color: u32,
    ds: u32,
    /// The allocated size of the framebuffer.
    w: usize,
    h: usize,
    /// The driver wouldn't map the pixel buffer, so frames are copied out of it instead, into
    /// `copied`.
    pub(crate) copy_only: bool,
    copied: Vec<u8>,

    /// Two pixel buffers take turns: a frame is copied into one while the one before may still be
    /// waiting to be collected. `reads[next]` is the one the next frame goes into; `pending` is the
    /// frame asked for and not yet handed over.
    reads: [GlRead; 2],
    next: usize,
    pub(crate) pending: Option<usize>,
    pub(crate) renderer: String,
    /// Converts frames for the encoder before they're read back (nv12.rs), where the context can
    /// and it's wanted; `nv12_tried` says it has been tried, and `nv12_problem` why not.
    pub(crate) nv12: Option<GlNv12>,
    nv12_tried: bool,
    pub(crate) nv12_problem: String,
}

/// Spots OpenGL drawn by the CPU: it works, far too slowly to play on, and would hold a low-end
/// server at full load.
pub(crate) fn software_renderer(name: &str) -> bool {
    let n = name.to_lowercase();
    ["gdi generic", "llvmpipe", "softpipe", "swrast", "software rasterizer", "swiftshader", "basic render driver"]
        .iter()
        .any(|s| n.contains(s))
        || name.is_empty()
}

/// A string the driver owns, from its address.
pub(crate) fn gl_string(p: usize) -> String {
    if p == 0 {
        return String::new();
    }
    // SAFETY: a string a driver's `glGetString` answered, which is NUL-terminated.
    unsafe { c_string_at(p) }
}

impl GlOut {
    pub(crate) fn new(req: GlRequest, depth: bool, stencil: bool, flip: bool) -> Result<GlOut, Error> {
        prepare_gpu();
        let mut p = platform::new_gl_platform(req)?;
        let mut o = GlOut {
            p: None,
            f: GlFuncs::default(),
            flip,
            depth,
            stenc: stencil,
            fbo: 0,
            color: 0,
            ds: 0,
            w: 0,
            h: 0,
            copy_only: false,
            copied: Vec::new(),
            reads: [GlRead::default(); 2],
            next: 0,
            pending: None,
            renderer: String::new(),
            nv12: None,
            nv12_tried: false,
            nv12_problem: String::new(),
        };
        if let Err(e) = o.f.load(p.as_ref()) {
            p.destroy();
            return Err(e);
        }
        // SAFETY: the driver's `glGetString`.
        o.renderer = gl_string(unsafe { call(o.f.get_string, &[GL_RENDERER_NAME]) });
        if software_renderer(&o.renderer) && (!processor_gl() || o.renderer.is_empty()) {
            let name = o.renderer.clone();
            p.destroy();
            return Err(Error::no_gpu_brackets(format!("OpenGL here is only {name}")));
        }
        o.p = Some(p);
        Ok(o)
    }

    /// The address of an OpenGL function from this context, or 0.
    pub(crate) fn proc_address(&self, name: &str) -> usize {
        self.p.as_ref().map_or(0, |p| p.proc(name))
    }

    /// Makes the framebuffer at least this big. The names stay the same, so a core holding them
    /// keeps working.
    pub(crate) fn resize(&mut self, w: i32, h: i32) -> Result<(), Error> {
        // Cores may claim a far larger maximum than they ever draw. Anything over this couldn't
        // reach the server anyway.
        let mut w = (w.max(1) as usize).min(MAX_FRAMEBUFFER);
        let mut h = (h.max(1) as usize).min(MAX_FRAMEBUFFER);
        if w <= self.w && h <= self.h && self.fbo != 0 {
            return Ok(());
        }
        w = w.max(self.w);
        h = h.max(self.h);
        let f = self.f;
        let (mut old_fb, mut old_tex, mut old_rb) = (0i32, 0i32, 0i32);
        // SAFETY: the driver's functions, called as OpenGL says, with room for what they write.
        unsafe {
            call(f.get_integerv, &[GL_FRAMEBUFFER_BND, addr_mut(&mut old_fb)]);
            call(f.get_integerv, &[GL_TEXTURE_BINDING_2D, addr_mut(&mut old_tex)]);
            call(f.get_integerv, &[GL_RENDERBUFFER_BND, addr_mut(&mut old_rb)]);
            if self.fbo == 0 {
                call(f.gen_framebuffers, &[1, addr_mut(&mut self.fbo)]);
                call(f.gen_textures, &[1, addr_mut(&mut self.color)]);
                if self.depth || self.stenc {
                    call(f.gen_renderbuffers, &[1, addr_mut(&mut self.ds)]);
                }
                for r in &mut self.reads {
                    call(f.gen_buffers, &[1, addr_mut(&mut r.pbo)]);
                }
            }
            call(f.bind_texture, &[GL_TEXTURE_2D, self.color as usize]);
            call(f.tex_parameteri, &[GL_TEXTURE_2D, GL_TEX_MIN_FILTER, GL_NEAREST]);
            call(f.tex_parameteri, &[GL_TEXTURE_2D, GL_TEX_MAG_FILTER, GL_NEAREST]);
            call(f.tex_image_2d, &[GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0]);
            call(f.bind_framebuffer, &[GL_FRAMEBUFFER, self.fbo as usize]);
            call(f.framebuffer_texture_2d, &[GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, self.color as usize, 0]);
            if self.ds != 0 {
                call(f.bind_renderbuffer, &[GL_RENDERBUFFER, self.ds as usize]);
                if self.stenc {
                    call(f.renderbuffer_storage, &[GL_RENDERBUFFER, GL_DEPTH24_STENCIL8, w, h]);
                    call(f.framebuffer_renderbuffer, &[GL_FRAMEBUFFER, GL_DEPTH_STENCIL_ATTACH, GL_RENDERBUFFER, self.ds as usize]);
                } else {
                    call(f.renderbuffer_storage, &[GL_RENDERBUFFER, GL_DEPTH_COMPONENT24, w, h]);
                    call(f.framebuffer_renderbuffer, &[GL_FRAMEBUFFER, GL_DEPTH_ATTACHMENT, GL_RENDERBUFFER, self.ds as usize]);
                }
            }
            let status = call(f.check_framebuffer_status, &[GL_FRAMEBUFFER]) as u32;
            call(f.clear, &[0x0000_4000]); // GL_COLOR_BUFFER_BIT: the first frame shows black, not old memory
            call(f.bind_texture, &[GL_TEXTURE_2D, old_tex as u32 as usize]);
            call(f.bind_renderbuffer, &[GL_RENDERBUFFER, old_rb as u32 as usize]);
            call(f.bind_framebuffer, &[GL_FRAMEBUFFER, old_fb as u32 as usize]);
            if status as usize != GL_FRAMEBUFFER_DONE {
                return Err(Error::other(format!("the graphics driver refused a {w}x{h} framebuffer (status {status:#x})")));
            }
        }
        self.w = w;
        self.h = h;
        Ok(())
    }

    /// Asks for a frame to be copied into a pixel buffer, after whatever the core has queued, and
    /// doesn't wait for it: the copy happens on the graphics card while the game carries on.
    /// Waiting for it straight after the core's frame held the game thread for all of the card's
    /// drawing, every frame, and on a busy machine for however long the thread then took to be
    /// woken. The frame is handed over by `collect` once the card is done with it.
    pub(crate) fn start_read(&mut self, h: &mut Handlers, w: usize, ht: usize) {
        if w == 0 || ht == 0 || w > self.w || ht > self.h {
            return;
        }
        self.have_room(h);
        let f = self.f;
        let (mut old_read, mut old_pack) = (0i32, 0i32);
        let (mut align, mut row, mut skip_r, mut skip_p) = (0i32, 0i32, 0i32, 0i32);
        // SAFETY: the driver's functions, called as OpenGL says, with room for what they write.
        unsafe {
            call(f.get_integerv, &[GL_READ_FRAMEBUFFER_BND, addr_mut(&mut old_read)]);
            call(f.get_integerv, &[GL_PIXEL_PACK_BND, addr_mut(&mut old_pack)]);
            call(f.get_integerv, &[GL_PACK_ALIGNMENT, addr_mut(&mut align)]);
            call(f.get_integerv, &[GL_PACK_ROW_LENGTH, addr_mut(&mut row)]);
            call(f.get_integerv, &[GL_PACK_SKIP_ROWS, addr_mut(&mut skip_r)]);
            call(f.get_integerv, &[GL_PACK_SKIP_PIXELS, addr_mut(&mut skip_p)]);
        }

        let idx = self.next;
        self.finish_fence(idx);
        // NV12 where the card can convert it: the target holds it, a byte a pixel, top row first.
        let (mut format, mut fb, mut rw, mut rh, mut gl_fmt, mut align1) = (FORMAT_XRGB8888, self.fbo, w, ht, GL_BGRA, 4usize);
        let (mut out_w, mut out_h) = (w, ht);
        if nv12_wanted() && !self.nv12_tried {
            self.nv12_tried = true;
            match GlNv12::new(self) {
                Ok(n) => self.nv12 = Some(n),
                Err(e) => self.nv12_problem = e.to_string(),
            }
        }
        if let Some(mut n) = self.nv12.take() {
            let (ow, oh) = ((w + 3) & !3, (ht + 1) & !1);
            if n.render(self, w, ht, ow, oh) {
                format = FORMAT_NV12;
                fb = n.fbo;
                rw = ow;
                rh = oh * 3 / 2;
                gl_fmt = nv12::GL_RED;
                align1 = 1;
                out_w = ow;
                out_h = oh;
            }
            self.nv12 = Some(n);
        }
        let pbo = self.reads[idx].pbo as usize;
        // SAFETY: as above.
        unsafe {
            call(f.bind_framebuffer, &[GL_READ_FRAMEBUFFER, fb as usize]);
            call(f.bind_buffer, &[GL_PIXEL_PACK_BUFFER, pbo]);
            let n = frame_size(format, out_w, out_h);
            if n > self.reads[idx].size {
                call(f.buffer_data, &[GL_PIXEL_PACK_BUFFER, n, 0, GL_STREAM_READ]);
                self.reads[idx].size = n;
            }
            call(f.pixel_storei, &[GL_PACK_ALIGNMENT, align1]);
            call(f.pixel_storei, &[GL_PACK_ROW_LENGTH, 0]);
            call(f.pixel_storei, &[GL_PACK_SKIP_ROWS, 0]);
            call(f.pixel_storei, &[GL_PACK_SKIP_PIXELS, 0]);
            call(f.read_pixels, &[0, 0, rw, rh, gl_fmt, GL_UNSIGNED_BYTE, 0]);
            self.reads[idx].fence = call(f.fence_sync, &[GL_SYNC_GPU_DONE, 0]);
            // On its way to the card now, so the fence can be waited on later without a flush.
            call(f.flush, &[]);
        }
        let rd = &mut self.reads[idx];
        rd.read_w = out_w;
        rd.read_h = out_h;
        rd.format = format;
        // SAFETY: as above.
        unsafe {
            call(f.pixel_storei, &[GL_PACK_ALIGNMENT, align as u32 as usize]);
            call(f.pixel_storei, &[GL_PACK_ROW_LENGTH, row as u32 as usize]);
            call(f.pixel_storei, &[GL_PACK_SKIP_ROWS, skip_r as u32 as usize]);
            call(f.pixel_storei, &[GL_PACK_SKIP_PIXELS, skip_p as u32 as usize]);
            call(f.bind_buffer, &[GL_PIXEL_PACK_BUFFER, old_pack as u32 as usize]);
            call(f.bind_framebuffer, &[GL_READ_FRAMEBUFFER, old_read as u32 as usize]);
        }
        self.pending = Some(idx);
        self.next = 1 - idx;
    }

    fn finish_fence(&mut self, idx: usize) {
        let fence = std::mem::take(&mut self.reads[idx].fence);
        if fence != 0 {
            // SAFETY: the driver's `glDeleteSync`, given a fence it made.
            unsafe { call(self.f.delete_sync, &[fence]) };
        }
    }

    /// Hands over the frame `start_read` asked for once the graphics card has finished it, waiting
    /// at most `wait` for that, and says whether it's still on its way.
    pub(crate) fn collect(&mut self, h: &mut Handlers, wait: Duration) -> bool {
        let Some(idx) = self.pending else { return false };
        let rd = self.reads[idx];
        if rd.fence == 0 || rd.read_w == 0 {
            self.pending = None;
            return false;
        }
        let f = self.f;
        let deadline = Instant::now() + wait;
        loop {
            // The timeout, 0, is a 64-bit argument: two words on a 32-bit system.
            #[cfg(target_pointer_width = "64")]
            let args = [rd.fence, 0, 0];
            #[cfg(not(target_pointer_width = "64"))]
            let args = [rd.fence, 0, 0, 0];
            // SAFETY: the driver's `glClientWaitSync`, given a fence it made.
            let r = unsafe { call(f.client_wait_sync, &args) } as u32;
            if r == GL_WAIT_FAILED {
                self.finish_fence(idx);
                self.pending = None;
                return false;
            }
            if r != GL_TIMEOUT_EXPIRED {
                break;
            }
            if Instant::now() >= deadline {
                return true;
            }
            std::thread::sleep(GL_POLL_STEP);
        }
        self.finish_fence(idx);
        self.pending = None;
        self.hand(h, idx);
        false
    }

    /// Hands over a frame still on its way before anything comes after it: frames go out in order.
    /// The card is then a whole frame behind, so there's no avoiding the wait. The two pixel
    /// buffers mean a new copy never goes into the one just read from, which some drivers would
    /// make wait as well.
    pub(crate) fn have_room(&mut self, h: &mut Handlers) {
        if self.pending.is_some() {
            self.collect(h, Duration::from_secs(2));
            self.pending = None; // a card that hasn't finished in that long has lost the frame
        }
    }

    /// Maps a finished pixel buffer and passes the frame on.
    fn hand(&mut self, h: &mut Handlers, idx: usize) {
        let f = self.f;
        let rd = self.reads[idx];
        let mut old_pack = 0i32;
        let (w, ht) = (rd.read_w, rd.read_h);
        let n = frame_size(rd.format, w, ht);
        let mut mapped_ptr = 0usize;
        // SAFETY: the driver's functions, called as OpenGL says, on this context's own buffer.
        unsafe {
            call(f.get_integerv, &[GL_PIXEL_PACK_BND, addr_mut(&mut old_pack)]);
            call(f.bind_buffer, &[GL_PIXEL_PACK_BUFFER, rd.pbo as usize]);
            if !self.copy_only {
                mapped_ptr = call(f.map_buffer_range, &[GL_PIXEL_PACK_BUFFER, 0, n, GL_MAP_READ]);
                if mapped_ptr == 0 {
                    // A Mac's OpenGL refuses to map the pixel buffer once one core's OpenGL
                    // renderer has run (GL_INVALID_OPERATION, though the buffer is this one's own,
                    // bound, unmapped and the right size), and every frame was lost. Copying it
                    // out works, so from then on it's copied.
                    call(f.get_error, &[]);
                    self.copy_only = true;
                }
            }
        }
        let mut copied = std::mem::take(&mut self.copied);
        let data: &[u8] = if mapped_ptr != 0 {
            // SAFETY: the driver mapped `n` bytes of the buffer for reading, until it is unmapped.
            unsafe { std::slice::from_raw_parts(mapped_ptr as *const u8, n) }
        } else {
            if copied.len() < n {
                copied.resize(n, 0);
            }
            // SAFETY: `copied` has room for `n` bytes, and the driver copies that many into it.
            unsafe { call(f.get_buffer_sub_data, &[GL_PIXEL_PACK_BUFFER, 0, n, copied.as_mut_ptr() as usize]) };
            &copied[..n]
        };
        if rd.format == FORMAT_NV12 {
            // Already the right way up, and already chosen to be seen.
            if let Some(send) = h.video_ready.as_mut().or(h.video.as_mut()) {
                send(data, w as i32, ht as i32, w as i32, FORMAT_NV12);
            }
        } else if let (true, Some(send)) = (self.flip, h.video_flipped.as_mut()) {
            send(data, w as i32, ht as i32, (w * 4) as i32, FORMAT_XRGB8888);
        } else if let Some(send) = h.video.as_mut() {
            send(data, w as i32, ht as i32, (w * 4) as i32, FORMAT_XRGB8888);
        }
        // SAFETY: as above.
        unsafe {
            if mapped_ptr != 0 {
                call(f.unmap_buffer, &[GL_PIXEL_PACK_BUFFER]);
            }
            call(f.bind_buffer, &[GL_PIXEL_PACK_BUFFER, old_pack as u32 as usize]);
        }
        self.copied = copied;
        self.reads[idx].read_w = 0;
        self.reads[idx].read_h = 0;
    }

    /// Lets go of everything, and the context.
    pub(crate) fn destroy(&mut self) {
        let f = self.f;
        if self.p.is_none() {
            return;
        }
        for i in 0..2 {
            self.finish_fence(i);
        }
        self.pending = None;
        if let Some(mut n) = self.nv12.take() {
            n.destroy(self);
        }
        // SAFETY: the driver's functions, deleting what this context made.
        unsafe {
            if self.fbo != 0 {
                call(f.delete_framebuffers, &[1, addr_mut(&mut self.fbo)]);
                call(f.delete_textures, &[1, addr_mut(&mut self.color)]);
                if self.ds != 0 {
                    call(f.delete_renderbuffers, &[1, addr_mut(&mut self.ds)]);
                }
                for r in &mut self.reads {
                    call(f.delete_buffers, &[1, addr_mut(&mut r.pbo)]);
                }
            }
        }
        if let Some(mut p) = self.p.take() {
            p.destroy();
        }
    }
}

#[cfg(test)]
mod tests;
