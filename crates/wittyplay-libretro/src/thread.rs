// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A thread for the core.

use crate::error::Error;

/// Emulators and graphics drivers use a good deal more stack than most code does; this much is
/// reserved, and only what's used is committed.
#[cfg(any(target_os = "linux", windows))]
const CORE_THREAD_STACK: usize = 16 << 20;

/// Runs `f` on a thread made for the core, and returns when it has finished.
///
/// Several cores run the game on stacks of their own (coroutines), and call back from there; a
/// thread with a big stack of its own is the safest place for one, and Linux and Windows give the
/// core one. Elsewhere `f` runs on the calling thread.
pub fn on_core_thread<F: FnOnce() + Send>(f: F) -> Result<(), Error> {
    #[cfg(any(target_os = "linux", windows))]
    {
        std::thread::scope(|s| {
            let h = std::thread::Builder::new()
                .name("core".into())
                .stack_size(CORE_THREAD_STACK)
                .spawn_scoped(s, f)
                .map_err(|_| Error::other("the system would not start a thread for the core"))?;
            h.join().map_err(|p| std::panic::resume_unwind(p))
        })
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        f();
        Ok(())
    }
}

/// The system's number for the thread this runs on, for tracing: not known except on Windows.
pub(crate) fn current_thread_id() -> usize {
    #[cfg(windows)]
    {
        // SAFETY: no arguments, no effect.
        (unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }) as usize
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_thread_runs_the_function_and_waits() {
        let mut ran = false;
        on_core_thread(|| ran = true).unwrap();
        assert!(ran);
    }
}
