// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Windows: the server starts the host in a job object, with a low-integrity token, at
//! below-normal priority, so there is little left to do from inside.

use std::fs::File;
use std::io;
use std::os::windows::io::{FromRawHandle, RawHandle};

use windows_sys::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};

use crate::{Error, Limits};

/// Has nothing to do here: the server sets the limits from outside.
pub fn confine(_l: &Limits) -> Result<(), Error> {
    Ok(())
}

/// Does little on Windows: the server starts the host in a job object, with a low-integrity token,
/// at below-normal priority. A demanding game asks for above-normal priority, which a process may
/// always do for itself.
///
/// Normal wasn't enough. A game is someone playing, now, and any other program at normal priority
/// or above shared the processor with it equally: on a busy machine (browsers, which raise
/// themselves to above normal, a transcode, a library scan) a Wii game ran at 2 to 13 frames a
/// second of its 60 while its own threads used a third of one processor thread, waiting for a
/// turn. Above normal still gives way to anything the system holds to be more urgent, and a game
/// uses a few threads at most, so the rest of the machine keeps going.
///
/// Every game also opts out of Windows' power throttling for itself. The runner has no window of
/// its own, so Windows 11 counts it as background work: it may put it on a laptop's efficiency
/// cores (EcoQoS), and it ignores its requests for a fine timer, so an emulator that paces its
/// frames and sound with short sleeps wakes late. Both made a Wii game's videos and sound choppy
/// on a machine with plenty to spare. A process may always ask this of itself.
pub fn apply(l: &Limits) -> Result<(), Error> {
    keep_pace();
    if l.normal {
        // SAFETY: the pseudo handle for this process is always valid.
        if unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}

/// PROCESS_POWER_THROTTLING_STATE: version 1, the controls taken over, and their state.
#[repr(C)]
struct PowerThrottlingState {
    version: u32,
    control_mask: u32,
    state_mask: u32,
}

type SetProcessInformationFn = unsafe extern "system" fn(HANDLE, i32, *const core::ffi::c_void, u32) -> i32;

/// Turns power throttling off for this process: execution speed (no EcoQoS) and timer resolution
/// (its timer requests are honoured though it has no window). Older Windows without the call, or
/// without the timer flag, keep what they did; nothing depends on it.
fn keep_pace() {
    const PROCESS_POWER_THROTTLING: i32 = 4; // PROCESS_INFORMATION_CLASS ProcessPowerThrottling
    const EXECUTION_SPEED: u32 = 0x1;
    const IGNORE_TIMER_RESOLUTION: u32 = 0x4;
    let kernel32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
    // SAFETY: kernel32 is NUL-terminated and kernel32.dll is always loaded.
    let module = unsafe { GetModuleHandleW(kernel32.as_ptr()) };
    if module.is_null() {
        return;
    }
    // SAFETY: the name is NUL-terminated; the module handle is valid.
    let Some(proc_addr) = (unsafe { GetProcAddress(module, c"SetProcessInformation".as_ptr().cast()) }) else {
        return;
    };
    // SAFETY: SetProcessInformation has exactly this signature in kernel32.
    let set: SetProcessInformationFn = unsafe { std::mem::transmute(proc_addr) };
    for mask in [EXECUTION_SPEED | IGNORE_TIMER_RESOLUTION, EXECUTION_SPEED] {
        // State 0: throttling off.
        let st = PowerThrottlingState { version: 1, control_mask: mask, state_mask: 0 };
        // SAFETY: st is a valid PROCESS_POWER_THROTTLING_STATE of the size given.
        let r =
            unsafe { set(GetCurrentProcess(), PROCESS_POWER_THROTTLING, (&raw const st).cast(), size_of::<PowerThrottlingState>() as u32) };
        if r != 0 {
            return;
        }
    }
}

/// Moves the protocol pipe somewhere a core can't write to by accident. A C library may already
/// have noted stdout's handle number, so that number is closed and, where the system hands it
/// straight back, reopened on NUL.
pub fn claim_stdout() -> io::Result<File> {
    // SAFETY: GetStdHandle only reads process state.
    let old = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    // SAFETY: as above.
    let stderr = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    // SAFETY: the pseudo handle for this process is always valid.
    let me = unsafe { GetCurrentProcess() };
    let mut private: HANDLE = std::ptr::null_mut();
    // SAFETY: old belongs to this process, and private is a valid place for the new handle.
    if unsafe { DuplicateHandle(me, old, me, &mut private, 0, 0, DUPLICATE_SAME_ACCESS) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: stderr is this process's own standard handle.
    if unsafe { SetStdHandle(STD_OUTPUT_HANDLE, stderr) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: old is a handle this process owns and no longer uses.
    if unsafe { CloseHandle(old) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let nul: Vec<u16> = "NUL\0".encode_utf16().collect();
    let mut extra: Vec<HANDLE> = Vec::new();
    for _ in 0..8 {
        // SAFETY: nul is NUL-terminated and the rest are plain values.
        let h = unsafe {
            CreateFileW(
                nul.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE || h == old {
            break;
        }
        extra.push(h);
    }
    for h in extra {
        // SAFETY: each was just opened here and is not used again.
        unsafe { CloseHandle(h) };
    }
    // SAFETY: private is a handle just duplicated for this process, owned by nothing else.
    Ok(unsafe { File::from_raw_handle(private as RawHandle) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Both ways a C library finds stdout: asking now, and the number it noted at start, which is
    /// what the claim closed. Writing to that one may fail, and that is fine.
    fn print_from_c(startup: HANDLE, s: &str) {
        use windows_sys::Win32::Storage::FileSystem::WriteFile;
        // SAFETY: the handles are used only to try a write; a failure is ignored.
        unsafe {
            let h = GetStdHandle(STD_OUTPUT_HANDLE);
            let mut n = 0u32;
            WriteFile(h, s.as_ptr(), s.len() as u32, &mut n, std::ptr::null_mut());
            WriteFile(startup, s.as_ptr(), s.len() as u32, &mut n, std::ptr::null_mut());
        }
    }

    /// A core that prints must not reach the protocol pipe. The test starts itself again, claims
    /// stdout there and then prints the way C code does.
    #[test]
    fn printing_cannot_reach_the_protocol() {
        if std::env::var("WITTYPLAY_STDOUT_CHILD").as_deref() == Ok("1") {
            // The number it noted at start, before the claim.
            // SAFETY: GetStdHandle only reads process state.
            let startup = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
            let mut out = match claim_stdout() {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("claim: {e}");
                    std::process::exit(1);
                }
            };
            print_from_c(startup, "noise");
            if let Err(e) = out.write_all(b"protocol") {
                eprintln!("write: {e}");
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["printing_cannot_reach_the_protocol", "--nocapture"])
            .env("WITTYPLAY_STDOUT_CHILD", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.ends_with("protocol"), "the pipe received {stdout:?}");
        assert!(!stdout.contains("noise"), "the pipe received {stdout:?}");
    }
}
