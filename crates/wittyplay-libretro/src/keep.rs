// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Keeps a graphics driver's libraries in memory. EGL and Vulkan load the driver when a context is made and unload it
//! with the last one, but a driver leaves the system a function to call when each thread that used it ends. With the
//! driver gone, that call goes to memory that isn't there, and ending a thread ends the whole process.

use std::collections::BTreeSet;
use std::ffi::{CStr, CString, c_int, c_void};

/// Every library loaded while this lives stays loaded until the process ends.
pub(crate) struct Keep(BTreeSet<CString>);

impl Keep {
    pub(crate) fn new() -> Keep {
        Keep(loaded())
    }
}

impl Drop for Keep {
    fn drop(&mut self) {
        for name in loaded().difference(&self.0) {
            // SAFETY: a library that is loaded already (or nothing, with RTLD_NOLOAD) is only marked to stay.
            unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD | libc::RTLD_NODELETE) };
        }
    }
}

/// The libraries in memory now, by the names they were loaded from.
fn loaded() -> BTreeSet<CString> {
    unsafe extern "C" fn each(info: *mut libc::dl_phdr_info, _: usize, names: *mut c_void) -> c_int {
        // SAFETY: the system gives a valid entry, and `names` is the set below, for as long as the call lasts.
        unsafe {
            let name = (*info).dlpi_name;
            if !name.is_null() && *name != 0 {
                (*names.cast::<BTreeSet<CString>>()).insert(CStr::from_ptr(name).to_owned());
            }
        }
        0
    }
    let mut names = BTreeSet::new();
    // SAFETY: `each` matches what is asked for, and nothing it does loads or unloads a library.
    unsafe { libc::dl_iterate_phdr(Some(each), std::ptr::from_mut(&mut names).cast()) };
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};

    /// A library opened under the guard is still there after it is closed, and one opened outside it is not.
    #[test]
    fn a_library_loaded_under_the_guard_stays() {
        let _lock = crate::tests_support::exclusive();
        let built = wittyplay_testbins::library("wittyplay-fakecore", "wittyplay_fakecore");
        let dir = tempfile::tempdir().unwrap();
        let open_and_close = |name: &str| {
            let path = dir.path().join(name);
            std::fs::copy(&built, &path).unwrap();
            // SAFETY: the fake core has no initialisers of its own.
            drop(unsafe { Library::open(Some(&path), RTLD_NOW | RTLD_LOCAL) }.unwrap());
            CString::new(path.to_str().unwrap()).unwrap()
        };
        let gone = open_and_close("gone.so");
        let guard = Keep::new();
        let path = dir.path().join("kept.so");
        std::fs::copy(&built, &path).unwrap();
        // SAFETY: as above.
        let lib = unsafe { Library::open(Some(&path), RTLD_NOW | RTLD_LOCAL) }.unwrap();
        drop(guard);
        drop(lib);
        let now = loaded();
        assert!(!now.contains(&gone), "closing a library leaves it loaded here, so this test shows nothing");
        assert!(now.contains(&CString::new(path.to_str().unwrap()).unwrap()));
    }
}
