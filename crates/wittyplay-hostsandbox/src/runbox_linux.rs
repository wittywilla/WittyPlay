// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Linux: what Go's `SysProcAttr` gave the runner (`Pdeathsig`, `Setpgid`, `Cloneflags` of
//! `CLONE_NEWUSER | CLONE_NEWNET | CLONE_NEWIPC` with the account mapped to itself and setgroups
//! denied, and for a private shared memory folder `CLONE_NEWNS` and `CAP_SYS_ADMIN` as an ambient
//! capability), done in the child between `fork` and `exec`.
//!
//! Go made the namespaces with `clone` and wrote the id maps from the parent. Here the child makes
//! them itself with `unshare` and writes its own maps, which the kernel allows for a single mapping
//! of its own ids. Only system calls that allocate nothing run there, as a forked child of a
//! multithreaded program may only do.

use std::ffi::CString;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};

use super::Boxed;

pub(super) use super::unix_common::{games_playing, kill_tree, lock_down};

const CAP_SYS_ADMIN: u32 = 21;
const PR_CAP_AMBIENT: libc::c_int = 47;
const PR_CAP_AMBIENT_RAISE: libc::c_ulong = 2;
const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;

#[repr(C)]
struct CapHeader {
    version: u32,
    pid: libc::c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CapData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

/// The id maps and flags, all made before the fork so the child allocates nothing.
struct Namespaces {
    flags: libc::c_int,
    uid_map: CString,
    gid_map: CString,
    private_shm: bool,
}

fn last_err() -> io::Error {
    io::Error::last_os_error()
}

fn write_file(path: &std::ffi::CStr, data: &[u8]) -> io::Result<()> {
    // SAFETY: path is NUL-terminated and outlives the call.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(last_err());
    }
    // SAFETY: fd is open, and data is a valid buffer of the length given.
    let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
    let e = last_err();
    // SAFETY: fd was opened above and is not used again.
    unsafe { libc::close(fd) };
    if n < 0 || n as usize != data.len() { Err(e) } else { Ok(()) }
}

/// Enters the new namespaces and maps the account to itself, with setgroups denied.
fn enter(ns: &Namespaces) -> io::Result<()> {
    // SAFETY: unshare takes flags only. In the forked child there is one thread, as a user
    // namespace needs.
    if unsafe { libc::unshare(ns.flags) } != 0 {
        return Err(last_err());
    }
    write_file(c"/proc/self/setgroups", b"deny")?;
    write_file(c"/proc/self/gid_map", ns.gid_map.to_bytes())?;
    write_file(c"/proc/self/uid_map", ns.uid_map.to_bytes())?;
    Ok(())
}

/// Makes `CAP_SYS_ADMIN` an ambient capability, which survives the `exec`: it has to be inheritable
/// as well as permitted first.
fn ambient_sys_admin() -> io::Result<()> {
    let mut hdr = CapHeader { version: LINUX_CAPABILITY_VERSION_3, pid: 0 };
    let mut data = [CapData::default(); 2];
    // SAFETY: capget and capset take a header and an array of two data structures (version 3), which
    // these are, and live for the calls. prctl takes integers.
    unsafe {
        if libc::syscall(libc::SYS_capget, &raw mut hdr, data.as_mut_ptr()) != 0 {
            return Err(last_err());
        }
        data[0].inheritable |= 1 << CAP_SYS_ADMIN;
        if libc::syscall(libc::SYS_capset, &raw mut hdr, data.as_ptr()) != 0 {
            return Err(last_err());
        }
        if libc::prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_RAISE, libc::c_ulong::from(CAP_SYS_ADMIN), 0, 0) != 0 {
            return Err(last_err());
        }
    }
    Ok(())
}

/// Runs in the child after `fork`, before `exec`.
fn child_setup(parent: libc::pid_t, ns: Option<&Namespaces>) -> io::Result<()> {
    // SAFETY: plain integer arguments.
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0) } != 0 {
        return Err(last_err());
    }
    // The server may have gone between the fork and the request above, and then no signal will come.
    // SAFETY: getppid, getpid and kill take integers; this ends only this child.
    unsafe {
        if libc::getppid() != parent {
            libc::kill(libc::getpid(), libc::SIGKILL);
        }
    }
    if let Some(ns) = ns {
        enter(ns)?;
        if ns.private_shm {
            ambient_sys_admin()?;
        }
    }
    Ok(())
}

fn namespaces(private_shm: bool) -> Option<Namespaces> {
    // SAFETY: getuid and getgid take nothing and cannot fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let mut flags = libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWIPC;
    if private_shm {
        flags |= libc::CLONE_NEWNS;
    }
    Some(Namespaces {
        flags,
        uid_map: CString::new(format!("{uid} {uid} 1")).ok()?,
        gid_map: CString::new(format!("{gid} {gid} 1")).ok()?,
        private_shm,
    })
}

/// Tries a user namespace once, because the settings that control this differ between kernels and a
/// container's seccomp profile can refuse it regardless. Tried in a forked child that does only
/// what a runner's child does.
pub(super) fn namespaces_allowed() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| {
        let Some(ns) = namespaces(false) else { return false };
        // SAFETY: the child does only system calls that allocate nothing, and ends with _exit.
        unsafe {
            let pid = libc::fork();
            if pid < 0 {
                return false;
            }
            if pid == 0 {
                libc::_exit(i32::from(enter(&ns).is_err()));
            }
            let mut status = 0;
            loop {
                let r = libc::waitpid(pid, &mut status, 0);
                if r == pid {
                    return libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
                }
                if r < 0 && last_err().kind() != io::ErrorKind::Interrupted {
                    return false;
                }
            }
        }
    })
}

pub(super) fn confine_child(cmd: &mut Command, want_private_shm: bool) -> Boxed {
    // In a group of its own, so that killing it reaches any children it made.
    cmd.process_group(0);
    let ns = if namespaces_allowed() { namespaces(want_private_shm) } else { None };
    let boxed = Boxed { namespaces: ns.is_some(), private_shm: ns.is_some() && want_private_shm };
    // SAFETY: getpid takes nothing.
    let parent = unsafe { libc::getpid() };
    // SAFETY: the closure runs between fork and exec and uses only system calls that allocate
    // nothing (child_setup); everything it reads was built before the fork.
    unsafe { cmd.pre_exec(move || child_setup(parent, ns.as_ref())) };
    boxed
}

type Task = Box<dyn FnOnce() + Send>;

/// Starts the child from a thread that lives as long as the process, since the parent-death signal
/// is sent when the thread that started the child ends, not the process.
pub(super) fn spawn(mut cmd: Command) -> io::Result<Child> {
    static KEEPER: OnceLock<Mutex<Sender<Task>>> = OnceLock::new();
    let keeper = KEEPER.get_or_init(|| {
        let (tx, rx) = channel::<Task>();
        std::thread::Builder::new()
            .name("runner-spawner".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            })
            .expect("the spawner thread starts");
        Mutex::new(tx)
    });
    let (back_tx, back_rx) = channel();
    let task: Task = Box::new(move || {
        let _ = back_tx.send(cmd.spawn());
    });
    keeper.lock().unwrap_or_else(|e| e.into_inner()).send(task).map_err(|_| io::Error::other("the spawner thread has ended"))?;
    back_rx.recv().map_err(|_| io::Error::other("the spawner thread has ended"))?
}
