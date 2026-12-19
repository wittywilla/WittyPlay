// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Opening a core, and finding what it exports.

use crate::error::Error;
use crate::ffi::Lib;

#[cfg(unix)]
mod imp {
    use super::*;
    use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_LOCAL, RTLD_NOW};

    /// Some cores use the maths library without saying so, because the frontends they are built
    /// for link it themselves. This runner doesn't, so it opens it for them.
    const MATH_LIBRARIES: [&str; 3] = ["libm.so.6", "libm.so", "libm.dylib"];

    fn open_flags(path: &str, flags: i32) -> Result<libloading::Library, String> {
        // SAFETY: opening a library runs its initialisers, which is what opening one means; the
        // runner opens a core only inside its sandbox.
        unsafe { Library::open(Some(path), flags) }.map(libloading::Library::from).map_err(|e| e.to_string())
    }

    /// Opens a core. `scratch` is a folder it may write to if it has to.
    pub(crate) fn open_library(path: &str, scratch: &str) -> Result<Lib, Error> {
        for name in MATH_LIBRARIES {
            if let Ok(lib) = open_flags(name, RTLD_NOW | RTLD_GLOBAL) {
                // Held for the life of the process, as the core's own code may call into it.
                std::mem::forget(lib);
                break;
            }
        }
        #[cfg(target_os = "linux")]
        let r = crate::execstack::without_exec_stack(path, scratch, &|p| open_flags(p, RTLD_NOW | RTLD_LOCAL));
        #[cfg(not(target_os = "linux"))]
        let r = {
            let _ = scratch;
            open_flags(path, RTLD_NOW | RTLD_LOCAL)
        };
        r.map(Lib).map_err(Error::Other)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode;

    // A damaged or foreign DLL can make Windows put up a dialog and wait for someone to click it,
    // which on a server nobody ever does. It should only be an error.
    const SEM_FAIL_CRITICAL_ERRORS: u32 = 0x0001;
    const SEM_NO_GP_FAULT_ERROR_BOX: u32 = 0x0002;
    const SEM_NO_OPEN_FILE_ERROR_BOX: u32 = 0x8000;

    /// Opens a core.
    pub(crate) fn open_library(path: &str, _scratch: &str) -> Result<Lib, Error> {
        // SAFETY: SetErrorMode only sets what the process does on a fault.
        unsafe { SetErrorMode(SEM_FAIL_CRITICAL_ERRORS | SEM_NO_GP_FAULT_ERROR_BOX | SEM_NO_OPEN_FILE_ERROR_BOX) };
        Lib::open(path).map_err(Error::Other)
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;

    /// Opens a core.
    pub(crate) fn open_library(path: &str, _scratch: &str) -> Result<Lib, Error> {
        Lib::open(path).map_err(Error::Other)
    }
}

pub(crate) use imp::open_library;
