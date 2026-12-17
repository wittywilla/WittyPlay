// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Calling C by machine word, and reading C memory.
//!
//! Everything this crate asks of a core, a graphics driver or the system goes through an address
//! found at run time (`dlsym`, `eglGetProcAddress`, `vkGetInstanceProcAddr`), so nothing is linked
//! to a library a machine might not have. Arguments travel as machine words, as they would in
//! a plain C call on every platform this runs on: an integer or a pointer takes one word, and a
//! callee that wants less reads the low part of it.

use std::ffi::{CStr, CString, c_char, c_void};

/// The longest string read from memory a core, or a driver, owns.
pub(crate) const MAX_C_STRING: usize = 1 << 20;

/// Calls the C function at `f` with these arguments, each one machine word, in the C calling
/// convention.
///
/// # Safety
/// `f` must be the address of a function that takes exactly these arguments (as words) and, when
/// it returns anything, returns an integer or a pointer; the arguments must mean what it expects.
pub(crate) unsafe fn ccall(f: usize, a: &[usize]) -> usize {
    // SAFETY: the caller promises `f` is such a function.
    unsafe { word_call_c(f, a) }
}

/// Calls the function at `f` as the system's own graphics and window libraries are called
/// (`stdcall` on 32-bit Windows, the C convention everywhere else).
///
/// # Safety
/// As for [`ccall`].
pub(crate) unsafe fn call(f: usize, a: &[usize]) -> usize {
    // SAFETY: the caller promises `f` is such a function.
    unsafe { word_call_system(f, a) }
}

macro_rules! arm {
    ($f:expr, $fn_ty:ty; $($arg:expr),*) => {
        // SAFETY: as for the caller of the function this is in.
        unsafe { std::mem::transmute::<usize, $fn_ty>($f)($($arg),*) }
    };
}

macro_rules! word_call {
    ($name:ident, $abi:literal) => {
        #[allow(clippy::too_many_lines)]
        unsafe fn $name(f: usize, a: &[usize]) -> usize {
            if f == 0 {
                return 0;
            }
            type W = usize;
            match *a {
                [] => arm!(f, unsafe extern $abi fn() -> W;),
                [a0] => arm!(f, unsafe extern $abi fn(W) -> W; a0),
                [a0, a1] => arm!(f, unsafe extern $abi fn(W, W) -> W; a0, a1),
                [a0, a1, a2] => arm!(f, unsafe extern $abi fn(W, W, W) -> W; a0, a1, a2),
                [a0, a1, a2, a3] => arm!(f, unsafe extern $abi fn(W, W, W, W) -> W; a0, a1, a2, a3),
                [a0, a1, a2, a3, a4] => arm!(f, unsafe extern $abi fn(W, W, W, W, W) -> W; a0, a1, a2, a3, a4),
                [a0, a1, a2, a3, a4, a5] => arm!(f, unsafe extern $abi fn(W, W, W, W, W, W) -> W; a0, a1, a2, a3, a4, a5),
                [a0, a1, a2, a3, a4, a5, a6] => {
                    arm!(f, unsafe extern $abi fn(W, W, W, W, W, W, W) -> W; a0, a1, a2, a3, a4, a5, a6)
                }
                [a0, a1, a2, a3, a4, a5, a6, a7] => {
                    arm!(f, unsafe extern $abi fn(W, W, W, W, W, W, W, W) -> W; a0, a1, a2, a3, a4, a5, a6, a7)
                }
                [a0, a1, a2, a3, a4, a5, a6, a7, a8] => {
                    arm!(f, unsafe extern $abi fn(W, W, W, W, W, W, W, W, W) -> W; a0, a1, a2, a3, a4, a5, a6, a7, a8)
                }
                [a0, a1, a2, a3, a4, a5, a6, a7, a8, a9] => {
                    arm!(f, unsafe extern $abi fn(W, W, W, W, W, W, W, W, W, W) -> W; a0, a1, a2, a3, a4, a5, a6, a7, a8, a9)
                }
                [a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10] => {
                    arm!(f, unsafe extern $abi fn(W, W, W, W, W, W, W, W, W, W, W) -> W; a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10)
                }
                _ => panic!("a call with more than 11 arguments"),
            }
        }
    };
}

word_call!(word_call_c, "C");
word_call!(word_call_system, "system");

/// A NUL-terminated copy of `s` to pass as a `char *`; lives as long as the returned value.
pub(crate) fn cstring(s: &str) -> CString {
    // A string with a NUL inside is cut there, as C would read it.
    let end = s.find('\0').unwrap_or(s.len());
    CString::new(&s.as_bytes()[..end]).unwrap_or_default()
}

/// Reads a C string from memory the core or the driver owns: at most [`MAX_C_STRING`] bytes, up to
/// the NUL. A null pointer reads as the empty string.
///
/// # Safety
/// `p` is null or points to readable memory that holds a NUL within [`MAX_C_STRING`] bytes, or is
/// readable for that many.
pub(crate) unsafe fn c_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: the caller promises the bytes are readable up to the NUL or the limit.
    unsafe {
        while n < MAX_C_STRING && *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), n)).into_owned()
    }
}

/// [`c_string`] for an address held as a number.
///
/// # Safety
/// As for [`c_string`].
pub(crate) unsafe fn c_string_at(p: usize) -> String {
    // SAFETY: as the caller promises for `c_string`.
    unsafe { c_string(p as *const c_char) }
}

/// A `char *` for a pinned string.
pub(crate) fn cstr_ptr(s: &CStr) -> *const c_char {
    s.as_ptr()
}

/// The address of a value, as the word a [`call`] takes.
pub(crate) fn addr<T>(p: &T) -> usize {
    std::ptr::from_ref(p) as usize
}

/// The address of a value that a call fills in, as a word.
pub(crate) fn addr_mut<T>(p: &mut T) -> usize {
    std::ptr::from_mut(p) as usize
}

/// A shared library opened at run time. It is never closed once a core has run from it: the
/// process is about to end, and a core's own threads may still be on their way out of its code.
pub(crate) struct Lib(pub(crate) libloading::Library);

impl Lib {
    /// The address of a symbol, or `None`.
    pub(crate) fn sym(&self, name: &str) -> Option<usize> {
        // SAFETY: the symbol is only turned into an address, never called here.
        let s = unsafe { self.0.get::<*const c_void>(name.as_bytes()) }.ok()?;
        let a = *s as usize;
        (a != 0).then_some(a)
    }

    /// Opens a library so that what it exports is found by whatever loads after it, as a core's own
    /// graphics calls are.
    #[cfg(unix)]
    pub(crate) fn open_global(name: &str) -> Result<Lib, String> {
        use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_NOW};
        // SAFETY: opening a library runs its initialisers, which is what opening one means.
        unsafe { Library::open(Some(name), RTLD_NOW | RTLD_GLOBAL) }.map(|l| Lib(l.into())).map_err(|e| e.to_string())
    }

    /// Opens a library by name or path with the system's default flags.
    #[cfg(windows)]
    pub(crate) fn open(name: &str) -> Result<Lib, String> {
        // SAFETY: opening a library runs its initialisers, which is what opening one means.
        unsafe { libloading::Library::new(name) }.map(Lib).map_err(|e| e.to_string())
    }
}
