// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Linux: resource limits, no new privileges, a syscall filter that refuses networking and
//! starting programs, and Landlock limiting writes.

use std::ffi::CString;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{Error, Limits, MAX_FILE_SIZE};

mod seccomp;

/// Tells the program, once [`confine`] has started it again, not to start it a second time.
/// Whoever starts a runner sets its environment, so nobody else can set this, and setting it only
/// skips the restart: [`apply`] still limits its own thread.
const RESTARTED_ENV: &str = "WITTYPLAY_WRITES_LIMITED";

/// Set by whoever starts a runner in a mount namespace of its own, and only then: without one,
/// this would mount over the whole machine's `/dev/shm`.
pub const PRIVATE_SHARED_MEMORY_ENV: &str = "WITTYPLAY_PRIVATE_SHM";

fn last_err() -> io::Error {
    io::Error::last_os_error()
}

fn ok_or_errno(r: libc::c_int) -> io::Result<()> {
    if r == 0 { Ok(()) } else { Err(last_err()) }
}

fn prctl(option: libc::c_int, a2: libc::c_ulong, a3: libc::c_ulong, a4: libc::c_ulong, a5: libc::c_ulong) -> io::Result<()> {
    // SAFETY: prctl takes plain integer arguments for the options used here; none is a pointer.
    ok_or_errno(unsafe { libc::prctl(option, a2, a3, a4, a5) })
}

/// Puts an empty folder over `/dev/shm`, seen by this process alone. A core that writes to shared
/// memory then has nothing of anyone else's to reach, and leaves nothing behind. If it can't be
/// done, the rule in Landlock still covers the system's.
fn make_private_shared_memory(l: &Limits) {
    let root = c"/";
    let none = c"";
    // SAFETY: all pointers are NUL-terminated C strings that outlive the call; data may be null.
    let r = unsafe { libc::mount(none.as_ptr(), root.as_ptr(), none.as_ptr(), libc::MS_REC | libc::MS_PRIVATE, std::ptr::null()) };
    if let Err(e) = ok_or_errno(r) {
        eprintln!("sandbox: no private shared memory: {e}");
        return;
    }
    let size = if l.memory_mb <= 0 { 2048 } else { l.memory_mb };
    let opts = CString::new(format!("size={size}m,mode=700")).expect("no NUL in a formatted number");
    let tmpfs = c"tmpfs";
    let shm = c"/dev/shm";
    // SAFETY: all pointers are NUL-terminated C strings that outlive the call.
    let r = unsafe { libc::mount(tmpfs.as_ptr(), shm.as_ptr(), tmpfs.as_ptr(), libc::MS_NOSUID | libc::MS_NODEV, opts.as_ptr().cast()) };
    if let Err(e) = ok_or_errno(r) {
        eprintln!("sandbox: no private shared memory: {e}");
    }
}

/// Limits writing for every thread this process will ever have. Landlock belongs to the thread
/// that asks for it and what that thread starts, and a process may already be running others. So
/// one thread asks, then becomes this same program again: that leaves only it, and every later
/// thread descends from it.
///
/// Call it first, before reading stdin or moving a descriptor, as the program runs from the top
/// again, and before [`apply`], whose filter refuses starting a program. A system without
/// Landlock has nothing to carry over, and [`apply`] reports that.
pub fn confine(l: &Limits) -> Result<(), Error> {
    if std::env::var_os(RESTARTED_ENV).is_some() {
        // SAFETY: called at the very start of the restarted program, which is still on one thread
        // in a runner; the test harness's other threads don't read this variable.
        unsafe { std::env::remove_var(RESTARTED_ENV) };
        return Ok(());
    }
    let private = std::env::var_os(PRIVATE_SHARED_MEMORY_ENV).is_some();
    if private {
        // SAFETY: as above, nothing else reads this variable concurrently.
        unsafe { std::env::remove_var(PRIVATE_SHARED_MEMORY_ENV) };
        make_private_shared_memory(l);
        // What let it make that goes now, and starting again takes the rest.
        let _ = prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL as _, 0, 0, 0);
    }
    // Without this limit nothing else starts.
    prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)?;
    landlock(l)?;
    let err = match std::env::current_exe() {
        Ok(exe) => {
            let mut args = std::env::args_os();
            let argv0 = args.next().unwrap_or_else(|| exe.clone().into_os_string());
            // exec only returns on failure. The restart marker goes in the new environment only, and
            // the private-memory one is left out of it.
            Command::new(&exe).arg0(argv0).args(args).env(RESTARTED_ENV, "1").env_remove(PRIVATE_SHARED_MEMORY_ENV).exec()
        }
        Err(e) => e,
    };
    Err(io::Error::other(format!("the write limit doesn't cover every thread: {err}")).into())
}

/// Boxes the process in: resource limits, no new privileges, a syscall filter that refuses
/// networking and starting programs, and Landlock limiting writes. Failures in the layers a kernel
/// or container doesn't offer are returned together, and the layers that worked stay on.
///
/// Call it from the thread that will run the core and keep to that thread: on Linux the priority
/// belongs to the calling thread and what it starts, and so does Landlock on kernels before it
/// could synchronise, unless [`confine`] came first. The syscall filter covers every thread.
#[allow(clippy::unnecessary_cast)] // the RLIMIT_* type differs between libcs
pub fn apply(l: &Limits) -> Result<(), Error> {
    let mut errs: Vec<io::Error> = Vec::new();
    let _ = setrlimit(libc::RLIMIT_CORE as i32, 0, 0);
    let _ = setrlimit(libc::RLIMIT_FSIZE as i32, MAX_FILE_SIZE, MAX_FILE_SIZE);
    if l.memory_mb > 0 {
        let data = (l.memory_mb as u64) << 20;
        if let Err(e) = setrlimit(libc::RLIMIT_DATA as i32, data, data) {
            errs.push(e);
        }
        // Graphics drivers map far more address space than a machine has memory, so with one
        // loaded only the data limit applies.
        if !l.gpu {
            let a = l.address_limit();
            if let Err(e) = setrlimit(libc::RLIMIT_AS as i32, a, a) {
                errs.push(e);
            }
        }
    }
    if !l.normal {
        // SAFETY: plain integer arguments.
        let _ = unsafe { libc::setpriority(libc::PRIO_PROCESS as _, 0, 5) };
    }
    let _ = prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as _, 0, 0, 0);
    match prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) {
        Err(e) => errs.push(e),
        Ok(()) => {
            if let Err(e) = landlock(l) {
                errs.push(e);
            }
            if let Err(e) = seccomp::install(TRUNCATE_LIMITED.load(Ordering::Relaxed)) {
                errs.push(e);
            }
        }
    }
    match Error::new(errs) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn setrlimit(resource: i32, cur: u64, max: u64) -> io::Result<()> {
    // A limit this account already has that is lower stays; asking for more would be refused.
    let mut old = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: old is a valid rlimit to write to.
    ok_or_errno(unsafe { libc::getrlimit(resource as _, &mut old) })?;
    let r = libc::rlimit { rlim_cur: (cur as libc::rlim_t).min(old.rlim_max), rlim_max: (max as libc::rlim_t).min(old.rlim_max) };
    // SAFETY: r is a valid rlimit that lives through the call.
    ok_or_errno(unsafe { libc::setrlimit(resource as _, &r) })
}

// The Landlock system calls and access rights, from the kernel's stable ABI.
const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;

const LANDLOCK_RULE_PATH_BENEATH: libc::c_long = 1;
const LANDLOCK_RESTRICT_SELF_TSYNC: libc::c_long = 1 << 3;

const ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
const ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
const ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
const ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
const ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
const ACCESS_FS_MAKE_REG: u64 = 1 << 8;
const ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
const ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
const ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
const ACCESS_FS_MAKE_SYM: u64 = 1 << 12;
const ACCESS_FS_TRUNCATE: u64 = 1 << 14; // since Landlock's third version

const LANDLOCK_CREATE_RULESET_VERSION: libc::c_long = 1;

const WRITE_ACCESS: u64 = ACCESS_FS_WRITE_FILE
    | ACCESS_FS_REMOVE_DIR
    | ACCESS_FS_REMOVE_FILE
    | ACCESS_FS_MAKE_CHAR
    | ACCESS_FS_MAKE_DIR
    | ACCESS_FS_MAKE_REG
    | ACCESS_FS_MAKE_SOCK
    | ACCESS_FS_MAKE_FIFO
    | ACCESS_FS_MAKE_BLOCK
    | ACCESS_FS_MAKE_SYM;

/// Says Landlock stops truncating outside the save folder here. The syscall filter makes up for
/// it if not.
pub(crate) static TRUNCATE_LIMITED: AtomicBool = AtomicBool::new(false);

/// The only things a graphics driver opens for writing that Landlock would otherwise refuse.
/// Opening them is how every driver talks to its card; a missing one is simply skipped.
const GPU_DEVICES: &[&str] = &[
    "/dev/dri",
    "/dev/dxg",
    "/dev/kfd",
    "/dev/nvidiactl",
    "/dev/nvidia0",
    "/dev/nvidia1",
    "/dev/nvidia2",
    "/dev/nvidia3",
    "/dev/nvidia-modeset",
    "/dev/nvidia-uvm",
    "/dev/nvidia-uvm-tools",
];

/// Whether this kernel has Landlock at all (the version query returns its ABI version).
#[cfg(test)]
pub(crate) fn landlock_available() -> bool {
    // SAFETY: the version query takes no pointers.
    let v = unsafe { libc::syscall(SYS_LANDLOCK_CREATE_RULESET, 0, 0, LANDLOCK_CREATE_RULESET_VERSION) };
    v > 0
}

fn open_path(path: &str) -> io::Result<OwnedFd> {
    open_path_bytes(path.as_bytes())
}

fn open_path_bytes(path: &[u8]) -> io::Result<OwnedFd> {
    let c = CString::new(path).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: c is a NUL-terminated string that outlives the call.
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(last_err());
    }
    // SAFETY: fd was just returned by open and nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn add_rule(ruleset: libc::c_long, access: u64, dir: &OwnedFd) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // struct landlock_path_beneath_attr is packed: u64 then s32.
    let mut rule = [0u8; 12];
    rule[..8].copy_from_slice(&access.to_ne_bytes());
    rule[8..].copy_from_slice(&dir.as_raw_fd().to_ne_bytes());
    // SAFETY: rule is 12 readable bytes laid out as the kernel's packed attr; it lives through the call.
    let r = unsafe { libc::syscall(SYS_LANDLOCK_ADD_RULE, ruleset, LANDLOCK_RULE_PATH_BENEATH, rule.as_ptr(), 0, 0, 0) };
    if r == 0 { Ok(()) } else { Err(last_err()) }
}

/// Landlock leaves reading alone (a core may load libraries from anywhere) and limits writing to
/// the save folder, to the graphics devices for a game that draws on one, and to shared memory
/// for a core that can't run without it.
fn landlock(l: &Limits) -> io::Result<()> {
    let mut access = WRITE_ACCESS;
    let mut device_access = ACCESS_FS_WRITE_FILE;
    // A kernel refuses a right newer than it knows of, so it's asked which version it has.
    // SAFETY: the version query takes no pointers.
    let v = unsafe { libc::syscall(SYS_LANDLOCK_CREATE_RULESET, 0, 0, LANDLOCK_CREATE_RULESET_VERSION) };
    if v >= 3 {
        access |= ACCESS_FS_TRUNCATE;
        device_access |= ACCESS_FS_TRUNCATE;
        TRUNCATE_LIMITED.store(true, Ordering::Relaxed);
    }
    let attr: u64 = access; // struct landlock_ruleset_attr { u64 handled_access_fs }
    // SAFETY: attr is 8 readable bytes matching the kernel's struct, passed with its size.
    let fd = unsafe { libc::syscall(SYS_LANDLOCK_CREATE_RULESET, &attr as *const u64, std::mem::size_of::<u64>(), 0) };
    if fd < 0 {
        return Err(last_err());
    }
    // SAFETY: the kernel just returned this descriptor and nothing else owns it; it closes on drop.
    let ruleset = unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) };
    use std::os::fd::AsRawFd;
    let rs = ruleset.as_raw_fd() as libc::c_long;
    if !l.save_dir.as_os_str().is_empty() {
        let dir = open_path_bytes(l.save_dir.as_os_str().as_bytes())?;
        add_rule(rs, access, &dir)?;
    }
    if l.shared_memory {
        // Not there is fine, as with a device: the core says what it does about that.
        if let Ok(dir) = open_path("/dev/shm") {
            add_rule(rs, access, &dir)?;
        }
    }
    if l.gpu {
        for dev in GPU_DEVICES {
            let Ok(d) = open_path(dev) else { continue };
            add_rule(rs, device_access, &d)?;
        }
    }
    // Every thread, where the kernel can do that; otherwise this one and its children.
    // SAFETY: plain integer arguments.
    if unsafe { libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, rs, LANDLOCK_RESTRICT_SELF_TSYNC, 0) } == 0 {
        return Ok(());
    }
    // SAFETY: plain integer arguments.
    if unsafe { libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, rs, 0, 0) } != 0 {
        return Err(last_err());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
