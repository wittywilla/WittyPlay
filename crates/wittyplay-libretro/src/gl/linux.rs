// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! EGL with no window and no display server: a server has neither. Each graphics card shows up as
//! an EGL device, so the fast one can be chosen directly.

use super::{GlPlatform, GlRequest, gl_string, software_renderer};
use crate::error::Error;
use crate::ffi::{Lib, addr_mut, call, cstring};
use crate::flags::processor_gl;
use std::sync::OnceLock;

const EGL_PLATFORM_DEVICE: usize = 0x313F;
const EGL_PLATFORM_SURFACELESS: usize = 0x31DD;
const EGL_OPENGL_API: usize = 0x30A2;
const EGL_OPENGL_ES_API: usize = 0x30A0;
const EGL_NONE: i32 = 0x3038;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_PBUFFER_BIT: i32 = 0x0001;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_OPENGL_BIT: i32 = 0x0008;
const EGL_OPENGL_ES2_BIT: i32 = 0x0004;
const EGL_OPENGL_ES3_BIT: i32 = 0x0040;
const EGL_WIDTH: i32 = 0x3057;
const EGL_HEIGHT: i32 = 0x3056;
const EGL_CONTEXT_MAJOR: i32 = 0x3098;
const EGL_CONTEXT_MINOR: i32 = 0x30FB;
const EGL_CONTEXT_PROFILE: i32 = 0x30FD;
const EGL_CORE_PROFILE_BIT: i32 = 0x1;
const EGL_COMPAT_PROFILE_BIT: i32 = 0x2;
const EGL_CONTEXT_FLAGS_KHR: i32 = 0x30FC;
const EGL_DEBUG_BIT_KHR: i32 = 0x1;

/// The EGL functions used, by address.
#[derive(Clone, Copy, Default)]
struct EglFuncs {
    get_proc: usize,
    get_platform_display: usize,
    query_devices: usize,
    initialize: usize,
    terminate: usize,
    bind_api: usize,
    choose_config: usize,
    create_context: usize,
    destroy_context: usize,
    make_current: usize,
    create_pbuffer: usize,
    destroy_surface: usize,
}

struct EglPlatform {
    f: EglFuncs,
    dpy: usize,
    ctx: usize,
    surf: usize,
}

/// Whether a context can be made is found out when one is.
pub(crate) fn gl_unavailable() -> Result<(), Error> {
    Ok(())
}

/// The EGL library, opened once and never closed: a core may use it too.
fn egl_lib() -> Result<&'static Lib, String> {
    static EGL: OnceLock<Result<&'static Lib, String>> = OnceLock::new();
    EGL.get_or_init(|| Lib::open_global("libEGL.so.1").map(|l| &*Box::leak(Box::new(l)))).clone()
}

/// The desktop OpenGL library, to find the functions EGL won't give out.
fn gl_lib() -> Option<&'static Lib> {
    static GL: OnceLock<Option<&'static Lib>> = OnceLock::new();
    *GL.get_or_init(|| {
        ["libOpenGL.so.0", "libGL.so.1", "libGLESv2.so.2"].iter().find_map(|l| Lib::open_global(l).ok()).map(|l| &*Box::leak(Box::new(l)))
    })
}

pub(crate) fn new_gl_platform(req: GlRequest) -> Result<Box<dyn GlPlatform>, Error> {
    let lib = egl_lib().map_err(|_| Error::no_gpu("no OpenGL library (libEGL) is installed"))?;
    let mut f = EglFuncs::default();
    for (name, slot) in [
        ("eglGetProcAddress", &mut f.get_proc),
        ("eglInitialize", &mut f.initialize),
        ("eglTerminate", &mut f.terminate),
        ("eglBindAPI", &mut f.bind_api),
        ("eglChooseConfig", &mut f.choose_config),
        ("eglCreateContext", &mut f.create_context),
        ("eglDestroyContext", &mut f.destroy_context),
        ("eglMakeCurrent", &mut f.make_current),
        ("eglCreatePbufferSurface", &mut f.create_pbuffer),
        ("eglDestroySurface", &mut f.destroy_surface),
    ] {
        match lib.sym(name) {
            Some(a) => *slot = a,
            None => return Err(Error::no_gpu(format!("this libEGL has no {name}"))),
        }
    }
    let get = |name: &str| -> usize {
        let n = cstring(name);
        // SAFETY: `eglGetProcAddress(name)`.
        unsafe { call(f.get_proc, &[n.as_ptr() as usize]) }
    };
    f.get_platform_display = get("eglGetPlatformDisplayEXT");
    f.query_devices = get("eglQueryDevicesEXT");

    let mut tried: Vec<String> = Vec::new();
    // `fallback` is an integrated card, taken if nothing better turns up; `on_cpu` is OpenGL the
    // processor runs, taken last of all and only where the core may use it (processor_gl).
    let mut fallback: Option<EglPlatform> = None;
    let mut on_cpu: Option<EglPlatform> = None;
    let mut attempt = |dpy: usize, tried: &mut Vec<String>| -> Option<EglPlatform> {
        let p = match start_egl(f, dpy, req) {
            Ok(p) => p,
            Err(e) => {
                tried.push(e);
                return None;
            }
        };
        let name = {
            let gl_get_string = p.proc("glGetString");
            // SAFETY: the driver's `glGetString`, asked for the renderer name.
            gl_string(unsafe { call(gl_get_string, &[super::GL_RENDERER_NAME]) })
        };
        if software_renderer(&name) {
            tried.push(name.clone());
            if processor_gl() && !name.is_empty() && on_cpu.is_none() {
                on_cpu = Some(p);
                return None;
            }
            p.destroy_context();
            return None;
        }
        if integrated_gpu(&name) {
            if fallback.is_none() {
                fallback = Some(p);
                return None;
            }
            p.destroy_context();
            return None;
        }
        Some(p)
    };
    if f.query_devices != 0 && f.get_platform_display != 0 {
        let mut devs = [0usize; 16];
        let mut n = 0i32;
        // SAFETY: `eglQueryDevicesEXT(max, devices, &count)`.
        let ok = unsafe { call(f.query_devices, &[16, devs.as_mut_ptr() as usize, addr_mut(&mut n)]) } & 0xff != 0;
        if ok {
            for d in devs.iter().take(n.clamp(0, 16) as usize) {
                // SAFETY: `eglGetPlatformDisplayEXT(platform, device, attribs)`.
                let dpy = unsafe { call(f.get_platform_display, &[EGL_PLATFORM_DEVICE, *d, 0]) };
                if dpy != 0
                    && let Some(p) = attempt(dpy, &mut tried)
                {
                    drop_all([fallback, on_cpu]);
                    return Ok(Box::new(p));
                }
            }
        }
    }
    // A stack with no device list, such as a virtual machine's.
    if f.get_platform_display != 0 {
        // SAFETY: `eglGetPlatformDisplayEXT(platform, native display, attribs)`.
        let dpy = unsafe { call(f.get_platform_display, &[EGL_PLATFORM_SURFACELESS, 0, 0]) };
        if dpy != 0
            && let Some(p) = attempt(dpy, &mut tried)
        {
            drop_all([fallback, on_cpu]);
            return Ok(Box::new(p));
        }
    }
    let (chosen, rest) = match (fallback, on_cpu) {
        (Some(p), other) => (Some(p), other),
        (None, other) => (other, None),
    };
    drop_all([rest, None]);
    if let Some(p) = chosen {
        if !p.make_current() {
            return Err(Error::other("the graphics driver would not make its context current"));
        }
        return Ok(Box::new(p));
    }
    Err(Error::no_gpu_brackets(format!("tried: {}", tried.join("; "))))
}

/// Lets go of contexts kept in case nothing better turned up.
fn drop_all(ps: [Option<EglPlatform>; 2]) {
    for p in ps.into_iter().flatten() {
        p.destroy_context();
    }
}

/// Points the graphics library at the host's card under WSL, where the only way to it is
/// `/dev/dxg` and nothing else says so. The library reads these through C, so that's how they're
/// set, for this process only. It has to be done before a core loads: some cores load the library
/// along with themselves.
pub(crate) fn prepare_gpu() {
    if std::fs::metadata("/dev/dxg").is_err() {
        return;
    }
    for (k, v) in [("GALLIUM_DRIVER", "d3d12"), ("MESA_D3D12_DEFAULT_ADAPTER_NAME", "NVIDIA")] {
        let (k, v) = (cstring(k), cstring(v));
        // SAFETY: both are NUL-terminated; an existing value stays (overwrite is 0). The runner
        // sets this before it starts any thread of its own.
        unsafe { libc::setenv(k.as_ptr(), v.as_ptr(), 0) };
    }
}

/// Spots a card that shares the machine's memory, to prefer any other. It is still far better than
/// none.
pub(crate) fn integrated_gpu(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("intel") && !n.contains(" arc")
}

fn start_egl(f: EglFuncs, dpy: usize, req: GlRequest) -> Result<EglPlatform, String> {
    let _driver = crate::keep::Keep::new();
    let (mut major, mut minor) = (0i32, 0i32);
    // SAFETY: EGL's functions, called as its headers say, with room for what they write.
    unsafe {
        if call(f.initialize, &[dpy, addr_mut(&mut major), addr_mut(&mut minor)]) & 0xff == 0 {
            return Err("eglInitialize failed".into());
        }
        let (mut api, mut renderable) = (EGL_OPENGL_API, EGL_OPENGL_BIT);
        if req.es {
            api = EGL_OPENGL_ES_API;
            renderable = if req.major >= 3 { EGL_OPENGL_ES3_BIT } else { EGL_OPENGL_ES2_BIT };
        }
        if call(f.bind_api, &[api]) & 0xff == 0 {
            return Err("this driver has no OpenGL".into());
        }
        let mut cfg_attr = [EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE, renderable, EGL_NONE];
        let (mut cfg, mut num) = (0usize, 0i32);
        if call(f.choose_config, &[dpy, cfg_attr.as_mut_ptr() as usize, addr_mut(&mut cfg), 1, addr_mut(&mut num)]) & 0xff == 0 || num == 0
        {
            return Err("this driver has no suitable configuration".into());
        }
        let mut attr: Vec<i32> = Vec::new();
        if req.major > 0 {
            attr.extend([EGL_CONTEXT_MAJOR, req.major, EGL_CONTEXT_MINOR, req.minor]);
        }
        if !req.es {
            if req.core {
                attr.extend([EGL_CONTEXT_PROFILE, EGL_CORE_PROFILE_BIT]);
            } else if req.major >= 3 {
                attr.extend([EGL_CONTEXT_PROFILE, EGL_COMPAT_PROFILE_BIT]);
            }
        }
        if req.debug {
            attr.extend([EGL_CONTEXT_FLAGS_KHR, EGL_DEBUG_BIT_KHR]);
        }
        attr.push(EGL_NONE);
        let ctx = call(f.create_context, &[dpy, cfg, 0, attr.as_ptr() as usize]);
        if ctx == 0 {
            return Err(format!("this driver can't make an OpenGL {}.{} context", req.major, req.minor));
        }
        let pb = [EGL_WIDTH, 16, EGL_HEIGHT, 16, EGL_NONE];
        let surf = call(f.create_pbuffer, &[dpy, cfg, pb.as_ptr() as usize]);
        let p = EglPlatform { f, dpy, ctx, surf };
        if !p.make_current() {
            p.destroy_context();
            return Err("the driver would not make its context current".into());
        }
        Ok(p)
    }
}

impl EglPlatform {
    fn destroy_context(&self) {
        // SAFETY: EGL's functions, on a context this made.
        unsafe {
            call(self.f.make_current, &[self.dpy, 0, 0, 0]);
            if self.surf != 0 {
                call(self.f.destroy_surface, &[self.dpy, self.surf]);
            }
            call(self.f.destroy_context, &[self.dpy, self.ctx]);
        }
    }
}

impl GlPlatform for EglPlatform {
    fn proc(&self, name: &str) -> usize {
        let b = cstring(name);
        // SAFETY: `eglGetProcAddress(name)`.
        let a = unsafe { call(self.f.get_proc, &[b.as_ptr() as usize]) };
        if a != 0 {
            return a;
        }
        gl_lib().and_then(|l| l.sym(name)).unwrap_or(0)
    }

    fn make_current(&self) -> bool {
        // SAFETY: `eglMakeCurrent(display, draw, read, context)`.
        unsafe { call(self.f.make_current, &[self.dpy, self.surf, self.surf, self.ctx]) & 0xff != 0 }
    }

    fn destroy(&mut self) {
        if self.ctx != 0 {
            self.destroy_context();
            self.ctx = 0;
            self.surf = 0;
        }
        // SAFETY: `eglTerminate(display)`.
        unsafe { call(self.f.terminate, &[self.dpy]) };
    }
}
