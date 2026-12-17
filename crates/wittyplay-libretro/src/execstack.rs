// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Opening a core that asks for an executable stack, from a private copy without that mark. No core
//! file changes, so what an administrator placed or the installer recorded stays as it was, and
//! every core gets the same treatment wherever it came from. The stack is never made executable:
//! on an older glibc that would have happened silently, and on a current one it's refused. A core
//! that asks for it and really does run code on its stack is stopped by the processor when it
//! tries, and that's its crash.

use crate::elfstack::{clear_exec_stack, exec_stack_mark};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;

/// Bounds what's read into memory to take the mark off. The largest core there is today is under
/// 100 MB.
const MAX_CORE_SIZE: u64 = 1 << 30;

/// Opens the core at `path` with `open`, from a copy without the mark when it has one. What
/// `open` is given is a path, and what it answers is passed back.
pub(crate) fn without_exec_stack<T>(
    path: &str,
    scratch: &str,
    open: &dyn Fn(&str) -> Result<T, String>,
) -> Result<T, String> {
    let Ok(mut f) = File::open(path) else {
        return open(path); // whoever opens it says what's wrong
    };
    let Some(mark) = exec_stack_mark(&f) else {
        return open(path);
    };
    let Ok(meta) = f.metadata() else {
        return open(path);
    };
    if meta.len() > MAX_CORE_SIZE {
        return open(path);
    }
    let mut b = Vec::with_capacity(meta.len() as usize);
    if let Err(e) = f.read_to_end(&mut b) {
        return Err(format!("reading the core: {e}"));
    }
    drop(f);
    clear_exec_stack(&mut b, mark.flags_at, mark.order)?;
    if let Ok(lib) = open_from_memory(&b, open) {
        return Ok(lib);
    }
    // Some systems forbid running anything from memory like that.
    open_from_scratch(&b, scratch, open)
}

/// Opens a library that has no file anywhere that anyone else can reach.
pub(crate) fn open_from_memory<T>(b: &[u8], open: &dyn Fn(&str) -> Result<T, String>) -> Result<T, String> {
    const NAME: &[u8] = b"wittyplay-core\0";
    // Kernels before 6.3 don't know MFD_EXEC, and mean the same without it.
    // SAFETY: memfd_create only reads the NUL-terminated name.
    let mut fd = unsafe { libc::memfd_create(NAME.as_ptr().cast(), libc::MFD_CLOEXEC | MFD_EXEC) };
    if fd < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
        // SAFETY: as above.
        fd = unsafe { libc::memfd_create(NAME.as_ptr().cast(), libc::MFD_CLOEXEC) };
    }
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // SAFETY: `fd` is a new descriptor nothing else owns; the file closes it when dropped.
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(b).map_err(|e| e.to_string())?;
    open(&format!("/proc/self/fd/{fd}"))
}

/// `MFD_EXEC`, which older `libc` versions don't name.
const MFD_EXEC: libc::c_uint = 0x0010;

/// Opens the copy from the save folder, the one place a game may write, and removes it straight
/// away: once it's mapped, the name isn't needed.
pub(crate) fn open_from_scratch<T>(
    b: &[u8],
    scratch: &str,
    open: &dyn Fn(&str) -> Result<T, String>,
) -> Result<T, String> {
    if scratch.is_empty() {
        return Err("this system won't run a core from memory, and there's no folder to run it from".into());
    }
    let mut n = 0u32;
    let (path, mut file) = loop {
        let path = std::path::Path::new(scratch).join(format!(".core-{}-{n}.so", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).mode_0600().open(&path) {
            Ok(f) => break (path, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e.to_string()),
        }
    };
    let written = file.write_all(b).and_then(|()| file.flush());
    drop(file);
    let r = match written {
        Ok(()) => path.to_str().ok_or_else(|| "the scratch folder's name isn't text".to_string()).and_then(open),
        Err(e) => Err(e.to_string()),
    };
    let _ = std::fs::remove_file(&path);
    r
}

/// `OpenOptions::mode` without importing the extension trait everywhere.
trait Mode0600 {
    fn mode_0600(&mut self) -> &mut Self;
}

impl Mode0600 for std::fs::OpenOptions {
    fn mode_0600(&mut self) -> &mut Self {
        std::os::unix::fs::OpenOptionsExt::mode(self, 0o600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elfstack::{Order, PT_GNU_STACK, tests::fake_elf};
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::process::Command;

    fn have_gcc() -> Option<PathBuf> {
        ["gcc", "cc"].into_iter().map(PathBuf::from).find(|c| Command::new(c).arg("--version").output().is_ok_and(|o| o.status.success()))
    }

    /// A real library that asks for an executable stack: refused by a current glibc, and opened
    /// here without the stack becoming executable. It needs a C compiler to make one.
    #[test]
    fn without_exec_stack_opens_a_real_library() {
        let Some(gcc) = have_gcc() else {
            eprintln!("no C compiler here");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("lib.c");
        std::fs::write(&src, "int answer(void) { return 42; }\n").unwrap();
        let lib = dir.path().join("marked.so");
        let out = Command::new(gcc).args(["-shared", "-fPIC", "-z", "execstack", "-o"]).arg(&lib).arg(&src).output().unwrap();
        if !out.status.success() {
            eprintln!("can't make a library: {}", String::from_utf8_lossy(&out.stderr));
            return;
        }
        let before = std::fs::read(&lib).unwrap();
        let got = RefCell::new(String::new());
        let opened = without_exec_stack(lib.to_str().unwrap(), dir.path().to_str().unwrap(), &|p| {
            *got.borrow_mut() = p.to_string();
            // What was opened has no executable-stack mark any more.
            let data = std::fs::read(p).map_err(|e| e.to_string())?;
            assert!(exec_stack_mark(data.as_slice()).is_none(), "what was opened still asks for an executable stack");
            Ok(7)
        })
        .unwrap();
        assert_eq!(opened, 7);
        assert!(got.borrow().starts_with("/proc/self/fd/"), "opened {}, a copy in memory was expected", got.borrow());
        assert_eq!(before, std::fs::read(&lib).unwrap(), "the core file itself changed");

        // And the fallback, for a system that won't run anything from memory.
        let b = b"anything";
        let r = open_from_scratch(b, dir.path().to_str().unwrap(), &|p| {
            let data = std::fs::read(p).map_err(|e| e.to_string())?;
            assert_eq!(data, b, "the scratch copy reads {data:?}");
            Ok(1)
        });
        assert_eq!(r, Ok(1));
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".core-")).collect();
        assert!(left.is_empty(), "the scratch copy stayed: {left:?}");
    }

    /// A core that doesn't ask is opened from where it is, with nothing copied.
    #[test]
    fn without_exec_stack_leaves_others_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.so");
        std::fs::write(&path, fake_elf(2, Order::Little, 6, &[1, PT_GNU_STACK])).unwrap();
        let got = RefCell::new(String::new());
        without_exec_stack(path.to_str().unwrap(), "", &|p| {
            *got.borrow_mut() = p.to_string();
            Ok(1)
        })
        .unwrap();
        assert_eq!(*got.borrow(), path.to_str().unwrap(), "opened {}, not the file", got.borrow());
    }
}
