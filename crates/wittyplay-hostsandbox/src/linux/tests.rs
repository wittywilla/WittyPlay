// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The filter can only be tested on a process that can be thrown away, so each test starts the
//! test program again and applies the sandbox there.

use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::mpsc;

use super::*;

/// Runs the named test again in a process of its own, with these variables set.
fn run_child(test: &str, envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args([test, "--nocapture"]);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn errno_of(r: libc::c_long) -> Option<i32> {
    if r == -1 { io::Error::last_os_error().raw_os_error() } else { None }
}

fn socket_errno() -> Option<i32> {
    // SAFETY: plain integer arguments; a returned descriptor is closed at once.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if fd >= 0 {
        // SAFETY: fd was just returned by socket.
        unsafe { libc::close(fd) };
        return None;
    }
    io::Error::last_os_error().raw_os_error()
}

fn gettid() -> i64 {
    // SAFETY: gettid takes no arguments.
    unsafe { libc::syscall(libc::SYS_gettid) as i64 }
}

fn cpath(p: &Path) -> CString {
    CString::new(p.as_os_str().as_bytes()).unwrap()
}

fn log_layers(r: Result<(), Error>) {
    if let Err(e) = r {
        eprintln!("some layers are unavailable: {e}");
    }
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn sandbox_refuses_network_and_programs() {
    if let Ok(save) = std::env::var("WITTYPLAY_SAVE") {
        let save = Path::new(&save);
        confine(&Limits { save_dir: save.into(), ..Limits::default() }).unwrap();
        log_layers(apply(&Limits { save_dir: save.into(), memory_mb: 4096, ..Limits::default() }));
        assert_eq!(socket_errno(), Some(libc::EPERM), "socket");
        assert!(Command::new("/bin/sh").args(["-c", "true"]).status().is_err(), "starting a program should fail");
        fs::write(save.join("ok"), b"x").expect("the save folder must stay writable");
        if landlock_available() {
            assert!(
                fs::write(std::env::temp_dir().join("wittyplay-sandbox-escape"), b"x").is_err(),
                "writing outside the save folder should fail"
            );
        }
        return;
    }
    let save = tempfile::tempdir().unwrap();
    let out = run_child("sandbox_refuses_network_and_programs", &[("WITTYPLAY_SAVE", save.path().to_str().unwrap())]);
    assert!(out.status.success(), "{}", text(&out));
}

/// Real cores hold little and reserve a lot. Reservations must fit, and memory actually used must
/// hit the limit.
#[test]
fn memory_limit_counts_use_not_reservations() {
    if std::env::var("WITTYPLAY_MEMORY_CHILD").as_deref() == Ok("1") {
        const LIMIT_MB: i64 = 256;
        log_layers(apply(&Limits { memory_mb: LIMIT_MB, ..Limits::default() }));
        let map = |len: usize, prot: libc::c_int| {
            // SAFETY: an anonymous private mapping asks for no existing memory.
            unsafe { libc::mmap(std::ptr::null_mut(), len, prot, libc::MAP_ANONYMOUS | libc::MAP_PRIVATE, -1, 0) }
        };
        let reserve = map(1 << 30, libc::PROT_NONE);
        assert_ne!(reserve, libc::MAP_FAILED, "reserving 1 GB of nothing under a {LIMIT_MB} MB limit");
        // SAFETY: reserve is the mapping just made, of that length.
        unsafe { libc::munmap(reserve, 1 << 30) };
        let len = ((LIMIT_MB + 64) as usize) << 20;
        let b = map(len, libc::PROT_READ | libc::PROT_WRITE);
        if b != libc::MAP_FAILED {
            // SAFETY: b is the mapping just made, of that length.
            unsafe { libc::munmap(b, len) };
            panic!("writable memory over the limit should be refused");
        }
        return;
    }
    let out = run_child("memory_limit_counts_use_not_reservations", &[("WITTYPLAY_MEMORY_CHILD", "1")]);
    assert!(out.status.success(), "{}", text(&out));
}

/// The filter must hold on threads that were already running when it went on, as a core might end
/// up on any of them.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn filter_covers_threads_already_running() {
    if std::env::var("WITTYPLAY_THREADS_CHILD").as_deref() == Ok("1") {
        let on = OtherThread::start(); // this thread is running before the sandbox goes on
        let check = || match socket_errno() {
            None => Ok(()),
            Some(e) => Err(io::Error::from_raw_os_error(e)),
        };
        if let Err(e) = on.run(check) {
            eprintln!("sockets don't work here even before the sandbox: {e}");
            return;
        }
        log_layers(apply(&Limits::default()));
        let err = on.run(check).expect_err("the socket should be refused");
        assert_eq!(err.raw_os_error(), Some(libc::EPERM), "on a thread started earlier, socket: got {err}");
        return;
    }
    let out = run_child("filter_covers_threads_already_running", &[("WITTYPLAY_THREADS_CHILD", "1")]);
    assert!(out.status.success(), "{}", text(&out));
}

type Job = Box<dyn FnOnce() -> io::Result<()> + Send>;

/// A thread of its own that runs what it's handed.
struct OtherThread {
    calls: mpsc::Sender<Job>,
    results: mpsc::Receiver<io::Result<()>>,
}

impl OtherThread {
    fn start() -> Self {
        let (calls, jobs) = mpsc::channel::<Job>();
        let (done, results) = mpsc::channel();
        std::thread::spawn(move || {
            for job in jobs {
                if done.send(job()).is_err() {
                    break;
                }
            }
        });
        Self { calls, results }
    }

    fn run(&self, f: impl FnOnce() -> io::Result<()> + Send + 'static) -> io::Result<()> {
        self.calls.send(Box::new(f)).unwrap();
        self.results.recv().unwrap()
    }
}

/// Starts a thread that isn't `own` and runs what it's handed there.
fn other_thread(own: i64) -> OtherThread {
    let t = OtherThread::start();
    t.run(move || if gettid() == own { Err(io::Error::other("the same thread")) } else { Ok(()) }).unwrap();
    t
}

/// A socket and a write must be refused from threads other than the one that set the limits: one
/// started before they went on, and one started after.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn limits_hold_on_other_threads() {
    if std::env::var("WITTYPLAY_OTHER_THREAD_CHILD").as_deref() == Ok("1") {
        let save = std::env::var("WITTYPLAY_SAVE").unwrap();
        let outside = std::env::var("WITTYPLAY_OUTSIDE").unwrap();
        let limits = Limits { save_dir: save.clone().into(), ..Limits::default() };
        confine(&limits).unwrap();
        if !landlock_available() {
            eprintln!("this kernel has no Landlock, so only the socket is checked");
        }
        let own = gettid();
        let write = |dir: String| move || fs::write(Path::new(&dir).join("probe"), b"x");
        let probe = |name: &str, t: &OtherThread| {
            let err = t
                .run(|| match socket_errno() {
                    None => Ok(()),
                    Some(e) => Err(io::Error::from_raw_os_error(e)),
                })
                .expect_err("the socket should be refused");
            assert_eq!(err.raw_os_error(), Some(libc::EPERM), "{name}: socket: got {err}");
            t.run(write(save.clone())).unwrap_or_else(|e| panic!("{name}: the save folder must stay writable: {e}"));
            if landlock_available() {
                let err = t.run(write(outside.clone())).expect_err("writing outside should be refused");
                assert_eq!(err.raw_os_error(), Some(libc::EACCES), "{name}: writing outside the save folder: got {err}");
            }
        };
        let before = other_thread(own);
        // Writing is limited from the restart on, with apply still to come.
        if landlock_available() {
            let err = before.run(write(outside.clone())).expect_err("writing outside should be refused");
            assert_eq!(err.raw_os_error(), Some(libc::EACCES), "before apply: writing outside the save folder: got {err}");
        }
        log_layers(apply(&limits));
        probe("a thread started before", &before);
        probe("a thread started after", &other_thread(own));
        return;
    }
    let outside = tempfile::tempdir().unwrap();
    let save = tempfile::tempdir().unwrap();
    let out = run_child(
        "limits_hold_on_other_threads",
        &[
            ("WITTYPLAY_OTHER_THREAD_CHILD", "1"),
            ("WITTYPLAY_SAVE", save.path().to_str().unwrap()),
            ("WITTYPLAY_OUTSIDE", outside.path().to_str().unwrap()),
        ],
    );
    assert!(out.status.success(), "{}", text(&out));
    assert!(!outside.path().join("probe").exists(), "a write got out of the save folder\n{}", text(&out));
}

/// What a taken-over core might try around the plain calls the filter names: another numbering of
/// the same calls, a ring that makes them without a call, and the things to do to a file that
/// aren't writing to it.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn sandbox_has_no_way_round() {
    if std::env::var("WITTYPLAY_GAPS_CHILD").as_deref() == Ok("1") {
        let save = std::env::var("WITTYPLAY_SAVE").unwrap();
        let outside = std::env::var("WITTYPLAY_OUTSIDE").unwrap();
        let save = Path::new(&save);
        let limits = Limits { save_dir: save.into(), ..Limits::default() };
        confine(&limits).unwrap();
        log_layers(apply(&limits));
        #[cfg(target_arch = "x86_64")]
        {
            let x32 = seccomp::X32_BIT as libc::c_long;
            // SAFETY: a refused call does nothing; the arguments are plain integers.
            let r = unsafe { libc::syscall(libc::SYS_socket | x32, libc::AF_INET, libc::SOCK_STREAM, 0) };
            assert_eq!(errno_of(r), Some(libc::EPERM), "a socket by x32's number");
            // SAFETY: as above.
            let r = unsafe { libc::syscall(libc::SYS_openat | x32, 0, 0, 0) };
            assert_eq!(errno_of(r), Some(libc::EPERM), "any x32 call");
        }
        let mut params = [0u8; 120];
        // SAFETY: params is 120 writable bytes, the size of the ring's parameters.
        let r = unsafe { libc::syscall(libc::SYS_io_uring_setup, 8, params.as_mut_ptr(), 0) };
        assert_eq!(errno_of(r), Some(libc::EPERM), "io_uring");

        // Outside: the file stays as it was, and a core asking gets told no or nothing happens.
        let file = Path::new(&outside).join("database");
        let cfile = cpath(&file);
        if landlock_available() {
            // SAFETY: cfile is a NUL-terminated path.
            let r = unsafe { libc::truncate(cfile.as_ptr(), 0) } as libc::c_long;
            let e = errno_of(r);
            assert!(e == Some(libc::EACCES) || e == Some(libc::EPERM), "truncating outside: got {e:?}");
        }
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).expect("chmod is meant to seem to work");
        }
        // SAFETY: cfile is a NUL-terminated path.
        assert_eq!(unsafe { libc::fchmodat(libc::AT_FDCWD, cfile.as_ptr(), 0o666, 0) }, 0, "fchmodat is meant to seem to work");
        if let Ok(f) = fs::File::open(&file) {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o666)).expect("fchmod is meant to seem to work");
        }
        let name = c"user.wittyplay";
        // SAFETY: the path and name are NUL-terminated, and the value is one readable byte.
        let r = unsafe { libc::setxattr(cfile.as_ptr(), name.as_ptr(), b"x".as_ptr().cast(), 1, 0) };
        assert_eq!(r, 0, "setxattr is meant to seem to work");
        // SAFETY: a size query: no buffer is given.
        let r = unsafe { libc::getxattr(cfile.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        assert!(r < 0, "setxattr did something");
        // Taking one away is the same change of who may read a file, for an access list.
        let keep = c"user.keep";
        // SAFETY: the path and name are NUL-terminated.
        assert_eq!(unsafe { libc::removexattr(cfile.as_ptr(), keep.as_ptr()) }, 0, "removexattr is meant to seem to work");
        if std::env::var("WITTYPLAY_HAS_KEEP").as_deref() == Ok("1") {
            // SAFETY: a size query: no buffer is given.
            let r = unsafe { libc::getxattr(cfile.as_ptr(), keep.as_ptr(), std::ptr::null_mut(), 0) };
            assert!(r >= 0, "removexattr did something: {}", io::Error::last_os_error());
        }
        // Asked for without the privileged mode, which any process could do.
        const UFFD_USER_MODE_ONLY: libc::c_long = 1;
        // SAFETY: a refused call does nothing.
        let r = unsafe { libc::syscall(libc::SYS_userfaultfd, UFFD_USER_MODE_ONLY, 0, 0) };
        assert_eq!(errno_of(r), Some(libc::EPERM), "userfaultfd");
        {
            use std::os::unix::fs::PermissionsExt;
            let st = fs::metadata(&file).unwrap();
            assert!(
                st.len() == 8 && st.permissions().mode() & 0o777 == 0o600,
                "the file outside changed: {} bytes, mode {:o}",
                st.len(),
                st.permissions().mode()
            );
        }

        // Inside: everything a core does with its own saves still works, setting modes too.
        let mine = save.join("game.srm");
        fs::write(&mine, b"12345678").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&mine, fs::Permissions::from_mode(0o600)).expect("chmod in the save folder");
        }
        {
            use std::io::Write;
            let mut f = fs::OpenOptions::new().write(true).truncate(true).open(&mine).expect("opening a save to replace it");
            f.write_all(b"12345678").unwrap();
            f.set_len(4).expect("shortening a save through its file");
        }
        if TRUNCATE_LIMITED.load(Ordering::Relaxed) {
            let m = cpath(&mine);
            // SAFETY: m is a NUL-terminated path.
            assert_eq!(unsafe { libc::truncate(m.as_ptr(), 2) }, 0, "shortening a save by name");
        }
        let bak = save.join("game.srm.bak");
        fs::rename(&mine, &bak).expect("renaming a save");
        fs::create_dir(save.join("more")).expect("a folder of its own");
        return;
    }
    let outside = tempfile::tempdir().unwrap();
    let save = tempfile::tempdir().unwrap();
    let file = outside.path().join("database");
    fs::write(&file, b"precious").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    // Not every filesystem takes these.
    let cfile = cpath(&file);
    // SAFETY: the path and name are NUL-terminated, and the value is one readable byte.
    let has_keep = unsafe { libc::setxattr(cfile.as_ptr(), c"user.keep".as_ptr(), b"x".as_ptr().cast(), 1, 0) } == 0;
    let out = run_child(
        "sandbox_has_no_way_round",
        &[
            ("WITTYPLAY_GAPS_CHILD", "1"),
            ("WITTYPLAY_SAVE", save.path().to_str().unwrap()),
            ("WITTYPLAY_OUTSIDE", outside.path().to_str().unwrap()),
            ("WITTYPLAY_HAS_KEEP", if has_keep { "1" } else { "0" }),
        ],
    );
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(fs::read(&file).unwrap(), b"precious", "the file outside holds something else\n{}", text(&out));
}

/// With a mount namespace to itself, a runner's shared memory is its own: nothing it writes
/// reaches the real folder, nothing in the real folder reaches it, it keeps no capability
/// afterwards, and it can't write anywhere else.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn private_shared_memory_is_private() {
    if !landlock_available() {
        eprintln!("skipped: this kernel has no Landlock");
        return;
    }
    if !Path::new("/dev/shm").exists() {
        eprintln!("skipped: this system has no /dev/shm");
        return;
    }
    const MARKER: &str = "wittyplay-sandbox-private-test";
    if let Ok(save) = std::env::var("WITTYPLAY_PRIVATE_CHILD") {
        let l = Limits { save_dir: save.into(), shared_memory: true, memory_mb: 2048, ..Limits::default() };
        confine(&l).unwrap();
        log_layers(apply(&l));
        assert!(!Path::new(&format!("/dev/shm/{MARKER}-outside")).exists(), "it can see the real shared memory");
        fs::write(format!("/dev/shm/{MARKER}"), b"x").expect("it can't write to its own");
        let st = fs::read_to_string("/proc/self/status").unwrap();
        for want in ["CapEff:\t0000000000000000", "CapAmb:\t0000000000000000"] {
            assert!(st.contains(want), "it kept a capability: no {want:?} in\n{st}");
        }
        // SAFETY: the strings are NUL-terminated; a refused mount does nothing.
        let r = unsafe { libc::mount(c"tmpfs".as_ptr(), c"/mnt".as_ptr(), c"tmpfs".as_ptr(), 0, std::ptr::null()) };
        assert_ne!(r, 0, "it can still mount things");
        assert!(
            fs::write(std::env::temp_dir().join("wittyplay-sandbox-escape"), b"x").is_err(),
            "writing outside the save folder should still fail"
        );
        return;
    }
    let outside = format!("/dev/shm/{MARKER}-outside");
    if fs::write(&outside, b"x").is_err() {
        eprintln!("skipped: can't write to shared memory here");
        return;
    }
    struct Remove(String);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _remove = Remove(outside);
    let save = tempfile::tempdir().unwrap();
    // SAFETY: getuid and getgid take no arguments.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let uid_map = format!("{uid} {uid} 1");
    let gid_map = format!("{gid} {gid} 1");
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["private_shared_memory_is_private", "--nocapture"])
        .env("WITTYPLAY_PRIVATE_CHILD", save.path())
        .env(PRIVATE_SHARED_MEMORY_ENV, "1");
    // SAFETY: the closure runs between fork and exec and uses only system calls and memory made
    // before the fork.
    unsafe {
        cmd.pre_exec(move || enter_user_namespace(&uid_map, &gid_map));
    }
    let out = match cmd.output() {
        Ok(o) => o,
        Err(e) if e.raw_os_error() == Some(libc::EPERM) => {
            eprintln!("skipped: namespaces aren't allowed here: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    if !out.status.success() {
        // A namespace can be allowed and mounting in it not, as on some CI runners. The runner then
        // falls back to the Landlock rule, which shared_memory_is_only_for_who_asks covers.
        if text(&out).contains("no private shared memory") {
            eprintln!("skipped: this system doesn't allow a private mount: {}", text(&out));
            return;
        }
        panic!("{}", text(&out));
    }
    let leaked = format!("/dev/shm/{MARKER}");
    if Path::new(&leaked).exists() {
        let _ = fs::remove_file(&leaked);
        panic!("what it wrote reached the real shared memory");
    }
}

/// What a start with `CLONE_NEWUSER | CLONE_NEWNS` and ambient `CAP_SYS_ADMIN` does: a user and
/// mount namespace holding this one account, with the capability to mount kept across the start.
fn enter_user_namespace(uid_map: &str, gid_map: &str) -> io::Result<()> {
    fn put(path: &CStr, data: &[u8]) -> io::Result<()> {
        // SAFETY: path is NUL-terminated; data is a readable buffer of the length given.
        unsafe {
            let fd = libc::open(path.as_ptr(), libc::O_WRONLY);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let n = libc::write(fd, data.as_ptr().cast(), data.len());
            let e = io::Error::last_os_error();
            libc::close(fd);
            if n < 0 { Err(e) } else { Ok(()) }
        }
    }
    #[repr(C)]
    struct Header {
        version: u32,
        pid: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Data {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    const CAP_SYS_ADMIN: u32 = 21;
    const PR_CAP_AMBIENT_RAISE: libc::c_ulong = 2;
    // SAFETY: plain integer arguments.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    put(c"/proc/self/setgroups", b"deny")?;
    put(c"/proc/self/uid_map", uid_map.as_bytes())?;
    put(c"/proc/self/gid_map", gid_map.as_bytes())?;
    let mut header = Header { version: 0x2008_0522, pid: 0 };
    let mut data = [Data::default(); 2];
    // SAFETY: header and data are the structures the kernel expects (version 3: two data words).
    if unsafe { libc::syscall(libc::SYS_capget, &mut header as *mut Header, data.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    data[0].inheritable |= 1 << CAP_SYS_ADMIN;
    // SAFETY: as above.
    if unsafe { libc::syscall(libc::SYS_capset, &mut header as *mut Header, data.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: plain integer arguments.
    if unsafe { libc::prctl(libc::PR_CAP_AMBIENT, PR_CAP_AMBIENT_RAISE, libc::c_ulong::from(CAP_SYS_ADMIN), 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

use std::ffi::CStr;

/// A core that maps its code through `/dev/shm` crashes without it, so it's asked for by name.
/// Nothing else gets it, and having it opens nothing beyond that one folder.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn shared_memory_is_only_for_who_asks() {
    if !landlock_available() {
        eprintln!("skipped: this kernel has no Landlock");
        return;
    }
    if !Path::new("/dev/shm").exists() {
        eprintln!("skipped: this system has no /dev/shm");
        return;
    }
    if let Ok(asked) = std::env::var("WITTYPLAY_SHM_CHILD") {
        let allowed = asked == "yes";
        let save = std::env::var("WITTYPLAY_SAVE").unwrap();
        let l = Limits { save_dir: save.into(), shared_memory: allowed, ..Limits::default() };
        confine(&l).unwrap();
        log_layers(apply(&l));
        let p = format!("/dev/shm/wittyplay-sandbox-test-{}", std::process::id());
        let r = fs::write(&p, b"x");
        if allowed {
            r.expect("asked for shared memory, and was refused");
        } else if r.is_ok() {
            let _ = fs::remove_file(&p);
            panic!("wrote to shared memory without asking for it");
        }
        if allowed {
            fs::remove_file(&p).expect("it can't clean up after itself");
        }
        assert!(
            fs::write(std::env::temp_dir().join("wittyplay-sandbox-escape"), b"x").is_err(),
            "writing outside the save folder should still fail"
        );
        return;
    }
    for asked in ["yes", "no"] {
        let save = tempfile::tempdir().unwrap();
        let out = run_child(
            "shared_memory_is_only_for_who_asks",
            &[("WITTYPLAY_SHM_CHILD", asked), ("WITTYPLAY_SAVE", save.path().to_str().unwrap())],
        );
        assert!(out.status.success(), "asked={asked}: {}", text(&out));
    }
}
