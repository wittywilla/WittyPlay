// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A hidden window with a WGL context: Windows has no other way to make one. Nothing is ever shown,
//! and no pixel reaches the window; cores draw to our framebuffer object and the frames are read
//! back from there.

use super::{GlPlatform, GlRequest};
use crate::error::Error;
use crate::ffi::{Lib, call, cstring};
use std::ffi::c_void;
use std::sync::OnceLock;
use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
use windows_sys::Win32::Graphics::OpenGL::{ChoosePixelFormat, PIXELFORMATDESCRIPTOR, SetPixelFormat};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, WNDCLASSEXW};

const WGL_CONTEXT_MAJOR_VERSION: i32 = 0x2091;
const WGL_CONTEXT_MINOR_VERSION: i32 = 0x2092;
const WGL_CONTEXT_FLAGS: i32 = 0x2094;
const WGL_CONTEXT_PROFILE_MASK: i32 = 0x9126;
const WGL_CORE_PROFILE: i32 = 0x0001;
const WGL_COMPAT_PROFILE: i32 = 0x0002;
const WGL_ES2_PROFILE: i32 = 0x0004;
const WGL_DEBUG_BIT: i32 = 0x0001;

/// The window class every hidden window here has.
const CLASS_NAME: &str = "WittyPlayGL";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The OpenGL library, opened once and never closed: a core may use it too.
fn opengl32() -> Result<&'static Lib, String> {
    static LIB: OnceLock<Result<&'static Lib, String>> = OnceLock::new();
    LIB.get_or_init(|| Lib::open("opengl32.dll").map(|l| &*Box::leak(Box::new(l)))).clone()
}

/// Makes a window nobody sees, for something that needs one: an OpenGL context, or a Vulkan
/// surface. Never shown: it isn't visible, and nothing shows it.
pub(crate) fn hidden_window() -> Result<usize, Error> {
    static CLASS: OnceLock<Result<(), String>> = OnceLock::new();
    let name = wide(CLASS_NAME);
    // SAFETY: a null name asks for this process's own module.
    let inst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let registered = CLASS.get_or_init(|| {
        // SAFETY: a plain structure of what the system asks for; all-zero is its empty state.
        let mut cls: WNDCLASSEXW = unsafe { std::mem::zeroed() };
        cls.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        cls.style = 0x20; // CS_OWNDC
        cls.lpfnWndProc = Some(DefWindowProcW);
        cls.hInstance = inst;
        cls.lpszClassName = name.as_ptr();
        // SAFETY: `cls` is filled in as the system asks.
        if unsafe { RegisterClassExW(&cls) } == 0 {
            return Err(format!("registering a window class: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    });
    if let Err(e) = registered {
        return Err(Error::other(e.clone()));
    }
    // 0x02000000 | 0x04000000 are WS_CLIPCHILDREN | WS_CLIPSIBLINGS; WS_VISIBLE isn't set, and nothing
    // calls ShowWindow.
    // SAFETY: the class is registered, and `name` is NUL-terminated.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            name.as_ptr(),
            name.as_ptr(),
            0x0200_0000 | 0x0400_0000,
            0,
            0,
            16,
            16,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(Error::other(format!("creating a hidden window: {}", std::io::Error::last_os_error())));
    }
    Ok(hwnd as usize)
}

/// Destroys a hidden window.
pub(crate) fn destroy_window(hwnd: usize) {
    // SAFETY: a window this process made.
    unsafe { DestroyWindow(hwnd as *mut c_void) };
}

struct WglPlatform {
    hwnd: usize,
    hdc: usize,
    hglrc: usize,
    gl: &'static Lib,
    delete_context: usize,
    make_current_fn: usize,
    get_proc: usize,
}

/// Whether a context can be made is found out when one is.
pub(crate) fn gl_unavailable() -> Result<(), Error> {
    Ok(())
}

/// Makes a context of the kind a core asked for, current on this thread. A context the driver can't
/// make is an error, not a quiet step down.
pub(crate) fn new_gl_platform(req: GlRequest) -> Result<Box<dyn GlPlatform>, Error> {
    let gl = opengl32().map_err(|e| Error::other(format!("this server has no OpenGL: {e}")))?;
    let sym = |n: &str| gl.sym(n).ok_or_else(|| Error::other(format!("this server has no OpenGL: no {n}")));
    let create_context = sym("wglCreateContext")?;
    let delete_context = sym("wglDeleteContext")?;
    let make_current_fn = sym("wglMakeCurrent")?;
    let get_proc = sym("wglGetProcAddress")?;
    let hwnd = hidden_window()?;
    let mut p = WglPlatform { hwnd, hdc: 0, hglrc: 0, gl, delete_context, make_current_fn, get_proc };
    // SAFETY: Win32 and WGL, called as their documentation says, on a window this made.
    unsafe {
        p.hdc = GetDC(hwnd as *mut c_void) as usize;
        let mut pfd: PIXELFORMATDESCRIPTOR = std::mem::zeroed();
        pfd.nSize = std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16;
        pfd.nVersion = 1;
        pfd.dwFlags = 0x4 | 0x20 | 0x1; // DRAW_TO_WINDOW | SUPPORT_OPENGL | DOUBLEBUFFER
        pfd.cColorBits = 32;
        pfd.cDepthBits = 24;
        pfd.cStencilBits = 8;
        let pf = ChoosePixelFormat(p.hdc as *mut c_void, &pfd);
        if pf == 0 {
            p.destroy();
            return Err(Error::other("this server has no OpenGL pixel format"));
        }
        if SetPixelFormat(p.hdc as *mut c_void, pf, &pfd) == 0 {
            let e = std::io::Error::last_os_error();
            p.destroy();
            return Err(Error::other(format!("setting the pixel format: {e}")));
        }
        // A legacy context first: it is the only way to reach the modern entry point.
        let legacy = call(create_context, &[p.hdc]);
        if legacy == 0 {
            let e = std::io::Error::last_os_error();
            p.destroy();
            return Err(Error::other(format!("creating an OpenGL context: {e}")));
        }
        call(make_current_fn, &[p.hdc, legacy]);
        let create_attribs = p.proc("wglCreateContextAttribsARB");
        let mut attribs: Vec<i32> = Vec::new();
        if req.major > 0 {
            attribs.extend([WGL_CONTEXT_MAJOR_VERSION, req.major, WGL_CONTEXT_MINOR_VERSION, req.minor]);
        }
        if req.es {
            attribs.extend([WGL_CONTEXT_PROFILE_MASK, WGL_ES2_PROFILE]);
        } else if req.core {
            attribs.extend([WGL_CONTEXT_PROFILE_MASK, WGL_CORE_PROFILE]);
        } else if req.major >= 3 {
            attribs.extend([WGL_CONTEXT_PROFILE_MASK, WGL_COMPAT_PROFILE]);
        }
        if req.debug {
            attribs.extend([WGL_CONTEXT_FLAGS, WGL_DEBUG_BIT]);
        }
        attribs.push(0);
        if create_attribs != 0 && (attribs.len() > 1 || req.es || req.core) {
            let ctx = call(create_attribs, &[p.hdc, 0, attribs.as_ptr() as usize]);
            if ctx == 0 {
                call(make_current_fn, &[0, 0]);
                call(delete_context, &[legacy]);
                p.destroy();
                return Err(Error::other(format!("the graphics driver can't make an OpenGL {}.{} context", req.major, req.minor)));
            }
            call(make_current_fn, &[p.hdc, ctx]);
            call(delete_context, &[legacy]);
            p.hglrc = ctx;
        } else {
            p.hglrc = legacy;
        }
    }
    Ok(Box::new(p))
}

/// Asks a two-GPU laptop for the fast one. The NVIDIA driver's hybrid-graphics layer reads this
/// variable when OpenGL starts, for this process only, so no system setting changes. Other drivers
/// ignore it. It has to be set before a core loads: some cores load OpenGL along with themselves.
pub(crate) fn prepare_gpu() {
    if std::env::var_os("SHIM_MCCOMPAT").is_none() {
        // SAFETY: the runner sets this before it starts any thread of its own.
        unsafe { std::env::set_var("SHIM_MCCOMPAT", "0x800000001") };
    }
}

impl GlPlatform for WglPlatform {
    fn proc(&self, name: &str) -> usize {
        let b = cstring(name);
        // SAFETY: `wglGetProcAddress(name)`.
        let a = unsafe { call(self.get_proc, &[b.as_ptr() as usize]) };
        // Some drivers answer 1, 2, 3 or -1 for "no"; OpenGL 1.1 lives in the DLL.
        if a <= 3 || a == usize::MAX {
            return self.gl.sym(name).unwrap_or(0);
        }
        a
    }

    fn make_current(&self) -> bool {
        // SAFETY: `wglMakeCurrent(dc, context)`.
        unsafe { call(self.make_current_fn, &[self.hdc, self.hglrc]) != 0 }
    }

    fn destroy(&mut self) {
        // SAFETY: WGL and Win32, on what this made.
        unsafe {
            if self.hglrc != 0 {
                call(self.make_current_fn, &[0, 0]);
                call(self.delete_context, &[self.hglrc]);
                self.hglrc = 0;
            }
            if self.hwnd != 0 {
                if self.hdc != 0 {
                    ReleaseDC(self.hwnd as *mut c_void, self.hdc as *mut c_void);
                }
                destroy_window(self.hwnd);
                self.hwnd = 0;
                self.hdc = 0;
            }
        }
    }
}
