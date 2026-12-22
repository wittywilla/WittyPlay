// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Windows: the job a runner lives in, ending it, and the server's priority while games play.

use std::io;
use std::process::{Child, Command};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, HIGH_PRIORITY_CLASS, OpenProcess, PROCESS_SET_QUOTA,
    PROCESS_TERMINATE, REALTIME_PRIORITY_CLASS, SetPriorityClass, TerminateProcess,
};

use super::{Boxed, Job};

/// A job object's handle: closing it kills what is in it.
#[derive(Debug)]
pub(super) struct JobHandle(HANDLE);

// SAFETY: a job handle is a kernel object handle, usable and closable from any thread.
unsafe impl Send for JobHandle {}
// SAFETY: as above; nothing here reads or changes it but Drop.
unsafe impl Sync for JobHandle {}

impl Drop for JobHandle {
    fn drop(&mut self) {
        // SAFETY: the handle was made by CreateJobObjectW, is closed only here, and the job object
        // keeps the limits for as long as the handle is open.
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) fn confine_child(_cmd: &mut Command, _want_private_shm: bool) -> Boxed {
    // Hidden window and priority are creation flags the stream crate sets; the job comes after the
    // start, and the low-integrity token is the runner's own (see the module doc of `runbox`).
    Boxed::default()
}

pub(super) fn spawn(mut cmd: Command) -> io::Result<Child> {
    cmd.spawn()
}

pub(super) fn namespaces_allowed() -> bool {
    false
}

/// Ends the process. Its job takes anything it started with it.
pub(super) fn kill_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    // SAFETY: OpenProcess takes plain values; the handle is closed below.
    let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if h.is_null() {
        return;
    }
    // SAFETY: h is a process handle with terminate access, closed once.
    unsafe {
        TerminateProcess(h, 1);
        CloseHandle(h);
    }
}

pub(super) fn lock_down(pid: u32, memory_mb: i64) -> (Job, Vec<io::Error>) {
    let mut errs = Vec::new();
    // SAFETY: no security attributes and no name: a new, unnamed job.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        errs.push(io::Error::last_os_error());
        return (Job::default(), errs);
    }
    let job = JobHandle(job);
    // SAFETY: the structure is plain data, and all zero is a valid "nothing set".
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    info.BasicLimitInformation.ActiveProcessLimit = 1;
    if memory_mb > 0 {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = usize::try_from(memory_mb).unwrap_or(usize::MAX).saturating_mul(1 << 20);
    }
    // SAFETY: job.0 is the handle just made; info is a valid structure of the size given.
    let ok = unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        errs.push(io::Error::last_os_error());
    }
    // SAFETY: plain values; the handle is closed below.
    let h = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
    if h.is_null() {
        errs.push(io::Error::last_os_error());
        return (Job::default(), errs); // dropping the job closes it
    }
    // SAFETY: both handles are valid.
    if unsafe { AssignProcessToJobObject(job.0, h) } == 0 {
        errs.push(io::Error::last_os_error());
    }
    // SAFETY: h was opened above and is not used again.
    unsafe { CloseHandle(h) };
    (Job { _handle: Some(job) }, errs)
}

struct Priority {
    raised: bool,
    was: u32,
}

static PRIORITY: Mutex<Priority> = Mutex::new(Priority { raised: false, was: 0 });

pub(super) fn games_playing(n: usize) {
    let mut p = PRIORITY.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the pseudo handle for this process is always valid.
    let me = unsafe { GetCurrentProcess() };
    if n > 0 && !p.raised {
        // SAFETY: as above.
        let was = unsafe { GetPriorityClass(me) };
        if was == 0 || was == ABOVE_NORMAL_PRIORITY_CLASS || was == HIGH_PRIORITY_CLASS || was == REALTIME_PRIORITY_CLASS {
            return;
        }
        // SAFETY: as above.
        if unsafe { SetPriorityClass(me, ABOVE_NORMAL_PRIORITY_CLASS) } != 0 {
            p.raised = true;
            p.was = was;
        }
    } else if n == 0 && p.raised {
        // SAFETY: as above.
        if unsafe { SetPriorityClass(me, p.was) } != 0 {
            p.raised = false;
        }
    }
}

/// The handle count of this process, for the leak test.
#[cfg(test)]
fn handle_count() -> u32 {
    use windows_sys::Win32::System::Threading::GetProcessHandleCount;
    let mut n = 0u32;
    // SAFETY: the pseudo handle is valid and n is a valid place for the count.
    assert!(unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) } != 0);
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every game starts a runner, and the server runs for months.
    #[test]
    fn starting_a_runner_leaves_no_handle_behind() {
        let round = || {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "exit 0"]);
            let mut child = cmd.spawn().unwrap();
            let (job, _errs) = lock_down(child.id(), 64);
            let _ = child.wait();
            drop(job);
        };
        round(); // anything that's only loaded the once
        let before = handle_count();
        for _ in 0..200 {
            round();
        }
        let after = handle_count();
        assert!(after <= before + 50, "{before} handles became {after} in 200 starts");
    }

    /// The job: one process, no more, and it ends when the job's handle is closed. The runner here
    /// is a copy of this test program that would sleep for a minute; closing the job must end it in
    /// moments. (A process the job ends may say it exited with 0, so the time is what's checked.)
    #[test]
    fn the_job_ends_the_runner_when_it_is_closed() {
        if std::env::var("WITTYPLAY_JOB_CHILD").as_deref() == Ok("1") {
            std::thread::sleep(std::time::Duration::from_secs(60));
            std::process::exit(0);
        }
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["runbox::imp::tests::the_job_ends_the_runner_when_it_is_closed", "--exact"]).env("WITTYPLAY_JOB_CHILD", "1");
        let mut child = cmd.spawn().unwrap();
        let (job, errs) = lock_down(child.id(), 256);
        assert!(errs.is_empty(), "{errs:?}");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(child.try_wait().unwrap().is_none(), "the runner ended before the job did");
        let start = std::time::Instant::now();
        drop(job);
        let _ = child.wait().unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "the job's end should have killed it");
    }

    #[test]
    fn kill_tree_ends_a_process() {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "ping -n 60 127.0.0.1 >nul"]);
        let mut child = cmd.spawn().unwrap();
        kill_tree(child.id());
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn priority_goes_up_while_games_play_and_back() {
        // SAFETY: the pseudo handle is valid.
        let before = unsafe { GetPriorityClass(GetCurrentProcess()) };
        games_playing(1);
        // SAFETY: as above.
        let during = unsafe { GetPriorityClass(GetCurrentProcess()) };
        games_playing(0);
        // SAFETY: as above.
        let after = unsafe { GetPriorityClass(GetCurrentProcess()) };
        assert!(during == ABOVE_NORMAL_PRIORITY_CLASS || during == before);
        assert_eq!(after, before);
    }
}
