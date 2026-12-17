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
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
};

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

/// Makes a job object with the limits a worker that reads untrusted files lives under: this process
/// may use `memory_mb` MiB (none when 0 or less), no process may be started from it (the job
/// allows one process, and nothing breaks away), and the job's end kills what is in it.
fn create_worker_job(memory_mb: i64) -> io::Result<HANDLE> {
    // SAFETY: no security attributes and no name: a new, unnamed job.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the structure is plain data, and all zero is a valid "nothing set".
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    info.BasicLimitInformation.ActiveProcessLimit = 1;
    if memory_mb > 0 {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = usize::try_from(memory_mb).unwrap_or(usize::MAX).saturating_mul(1 << 20);
    }
    // SAFETY: job is the handle just made; info is a valid structure of the size given.
    let ok = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: job was made here and is not used again.
        unsafe { CloseHandle(job) };
        return Err(e);
    }
    Ok(job)
}

/// For a worker process that decodes untrusted files (the archive reader): below-normal priority,
/// and a job object that limits its memory to `limits.memory_mb`, allows no child process and ends
/// with the process, as the Go `gamearchive` worker did. Call it first thing in the worker.
///
/// The job's handle is kept open for the life of the process: closing it would kill the worker.
pub fn confine_worker(limits: &Limits) -> Result<(), Error> {
    // SAFETY: the pseudo handle for this process is always valid.
    let me = unsafe { GetCurrentProcess() };
    // SAFETY: as above. A failure is no reason to run unboxed, but the job below still matters.
    let _ = unsafe { SetPriorityClass(me, BELOW_NORMAL_PRIORITY_CLASS) };
    let job = create_worker_job(limits.memory_mb)?;
    // SAFETY: job is the handle just made, and me is this process.
    if unsafe { AssignProcessToJobObject(job, me) } == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: job was made here and is not used again.
        unsafe { CloseHandle(job) };
        return Err(e.into());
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

    /// The job a worker lives in has the memory limit, one process, and kill on close.
    #[test]
    fn the_worker_job_has_its_limits() {
        use windows_sys::Win32::System::JobObjects::QueryInformationJobObject;
        let job = create_worker_job(512).unwrap();
        // SAFETY: the structure is plain data.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: job is a valid handle; info is a valid buffer of the size given.
        let ok = unsafe {
            QueryInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        let want = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        assert_eq!(info.BasicLimitInformation.LimitFlags & want, want);
        assert_eq!(info.BasicLimitInformation.ActiveProcessLimit, 1);
        assert_eq!(info.ProcessMemoryLimit, 512 << 20);
        // SAFETY: the job was made here and is not used again.
        unsafe { CloseHandle(job) };
        // No memory limit asked for: no memory flag.
        let job = create_worker_job(0).unwrap();
        // SAFETY: as above.
        unsafe {
            QueryInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        assert_eq!(info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_PROCESS_MEMORY, 0);
        // SAFETY: as above.
        unsafe { CloseHandle(job) };
    }
}
