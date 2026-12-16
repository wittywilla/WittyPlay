// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The syscall filter. On x86-64 and 64-bit Arm it refuses what no emulator needs and makes a few
//! calls that change a file's owner or mode seem to work without doing anything. Everything else
//! stays allowed: a core may use threads, files and memory mapping in ways nobody can list in
//! advance. On 32-bit Linux every network call goes through one shared call, and the filter isn't
//! worth the risk untested; those hosts still get the other layers.

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub(super) fn install(_truncate_limited: bool) -> std::io::Result<()> {
    Ok(())
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(super) use filter::install;

#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
pub(crate) use filter::X32_BIT;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod filter {
    use std::io;

    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xC000_003E; // AUDIT_ARCH_X86_64
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xC000_00B7; // AUDIT_ARCH_AARCH64

    /// What no emulator needs. Everything else stays allowed.
    pub(crate) fn denied() -> Vec<u32> {
        [
            libc::SYS_socket,
            libc::SYS_socketpair,
            libc::SYS_connect,
            libc::SYS_bind,
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
            libc::SYS_execve,
            libc::SYS_execveat,
            libc::SYS_ptrace,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_mount,
            libc::SYS_umount2,
            libc::SYS_unshare,
            libc::SYS_setns,
            libc::SYS_pivot_root,
            libc::SYS_chroot,
            libc::SYS_kexec_load,
            libc::SYS_kexec_file_load,
            libc::SYS_init_module,
            libc::SYS_finit_module,
            libc::SYS_delete_module,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
            libc::SYS_userfaultfd,
            // A ring reaches the network and the rest of this list without any of these calls.
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
        ]
        .into_iter()
        .map(|n| n as u32)
        .collect()
    }

    // Call numbers newer than some versions of the system package.
    const SYS_FCHMODAT2: u32 = 452;
    const SYS_SETXATTRAT: u32 = 463;
    const SYS_REMOVEXATTRAT: u32 = 466;

    /// These seem to work and do nothing. Landlock has no word on who owns a file or what its mode
    /// is, and a filter can't see a path, so these can't be limited to the save folder. A core that
    /// sets a mode on its own save carries on none the worse.
    pub(crate) fn pretended() -> Vec<u32> {
        let mut v: Vec<u32> = [
            libc::SYS_fchmod,
            libc::SYS_fchmodat,
            SYS_FCHMODAT2 as libc::c_long,
            libc::SYS_fchown,
            libc::SYS_fchownat,
            libc::SYS_setxattr,
            libc::SYS_lsetxattr,
            libc::SYS_fsetxattr,
            SYS_SETXATTRAT as libc::c_long,
            libc::SYS_removexattr,
            libc::SYS_lremovexattr,
            libc::SYS_fremovexattr,
            SYS_REMOVEXATTRAT as libc::c_long,
        ]
        .into_iter()
        .map(|n| n as u32)
        .collect();
        // The older calls of the same kind that only x86-64 has: 64-bit Arm only ever had the newer ones.
        #[cfg(target_arch = "x86_64")]
        v.extend([libc::SYS_chmod, libc::SYS_chown, libc::SYS_lchown].into_iter().map(|n| n as u32));
        v
    }

    const BPF_LD: u16 = 0x00;
    const BPF_JMP: u16 = 0x05;
    const BPF_RET: u16 = 0x06;
    const BPF_W: u16 = 0x00;
    const BPF_ABS: u16 = 0x20;
    const BPF_JEQ: u16 = 0x10;
    const BPF_JGE: u16 = 0x30;
    const BPF_K: u16 = 0x00;

    const RET_ALLOW: u32 = 0x7fff_0000;
    /// SECCOMP_RET_ERRNO with EPERM.
    const RET_ERRNO: u32 = 0x0005_0000 | 1;
    /// SECCOMP_RET_ERRNO with no error: it did nothing, and says it worked.
    const RET_NOOP: u32 = 0x0005_0000;

    /// x32 is the same architecture with its own numbering: this bit and then a number. Comparing
    /// numbers one by one would miss every call in it, and nothing here uses it.
    pub(crate) const X32_BIT: u32 = 0x4000_0000;

    fn insn(code: u16, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
        libc::sock_filter { code, jt, jf, k }
    }

    /// The whole program. A refused call fails with EPERM, so a core that tries to reach the
    /// network gets an error it can handle, not a crash.
    pub(crate) fn program(truncate_limited: bool) -> Vec<libc::sock_filter> {
        let mut f = vec![
            // seccomp_data: nr at offset 0, arch at offset 4. Any other architecture's calling
            // convention is refused outright, because its call numbers would mean something else.
            insn(BPF_LD | BPF_W | BPF_ABS, 0, 0, 4),
            insn(BPF_JMP | BPF_JEQ | BPF_K, 1, 0, AUDIT_ARCH),
            insn(BPF_RET | BPF_K, 0, 0, RET_ERRNO),
            insn(BPF_LD | BPF_W | BPF_ABS, 0, 0, 0),
            insn(BPF_JMP | BPF_JGE | BPF_K, 0, 1, X32_BIT),
            insn(BPF_RET | BPF_K, 0, 0, RET_ERRNO),
        ];
        let mut refuse = denied();
        if !truncate_limited {
            // Landlock on this kernel can't stop truncating by name. Through a descriptor is still
            // fine: one that writes only opens in the save folder.
            refuse.push(libc::SYS_truncate as u32);
        }
        for nr in refuse {
            f.push(insn(BPF_JMP | BPF_JEQ | BPF_K, 0, 1, nr));
            f.push(insn(BPF_RET | BPF_K, 0, 0, RET_ERRNO));
        }
        for nr in pretended() {
            f.push(insn(BPF_JMP | BPF_JEQ | BPF_K, 0, 1, nr));
            f.push(insn(BPF_RET | BPF_K, 0, 0, RET_NOOP));
        }
        f.push(insn(BPF_RET | BPF_K, 0, 0, RET_ALLOW));
        f
    }

    const SECCOMP_SET_MODE_FILTER: libc::c_long = 1;
    const SECCOMP_FILTER_FLAG_TSYNC: libc::c_long = 1;

    /// Installs the filter on every thread in the process, the ones already started included. A
    /// filter set the older way covers only the calling thread and its children, which might not
    /// be the thread a core ends up on.
    pub(crate) fn install(truncate_limited: bool) -> io::Result<()> {
        let mut f = program(truncate_limited);
        let prog = libc::sock_fprog { len: f.len() as u16, filter: f.as_mut_ptr() };
        // SAFETY: prog points at f, which is valid and unchanged for the call; the kernel copies it.
        let r = unsafe {
            libc::syscall(libc::SYS_seccomp, SECCOMP_SET_MODE_FILTER, SECCOMP_FILTER_FLAG_TSYNC, &prog as *const libc::sock_fprog)
        };
        if r == 0 {
            return Ok(());
        }
        // One thread is better than none, but the log must say it isn't all of them.
        // SAFETY: as above; PR_SET_SECCOMP in filter mode takes a pointer to the program.
        let r = unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER as libc::c_ulong, &prog as *const libc::sock_fprog) };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
        Err(io::Error::other("the syscall filter covers only one thread"))
    }
}
