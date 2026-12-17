# wittyplay-hostsandbox

Ports Go `hostsandbox/` and `sandbox/lowlabel/`. Unsafe is allowed in this crate (`#![allow(unsafe_code)]`), each block has a `// SAFETY:` line. Uses `libc` on Unix and `windows-sys` on Windows.

## Public API

Call in this order in the runner: `confine(&limits)` first thing in `main` (before reading stdin or moving a descriptor), `claim_stdout()` next, then `apply(&limits)` on the thread that will run the core, then load the core. `lowlabel::folder(dir)` (Windows only) is for the stream crate.

## Names

| Go | Rust |
|---|---|
| `Limits{SaveDir, MemoryMB, GPU, Normal, SharedMemory, LargeAddressSpace}` | `Limits{save_dir: PathBuf, memory_mb: i64, gpu, normal, shared_memory, large_address_space}` (`Default`) |
| `Limits.addressLimit`, `addressSpace`, `largeAddressSpace`, `maxFileSize` | `Limits::address_limit`, `address_space`, `LARGE_ADDRESS_SPACE`, `MAX_FILE_SIZE` |
| `Confine` | `confine` (Linux: Landlock, then re-exec; elsewhere a no-op) |
| `Apply` (errors.Join) | `apply`, returning `Error` (holds every failed layer; `errors()`, newline-joined Display) |
| `PrivateSharedMemoryEnv` | `PRIVATE_SHARED_MEMORY_ENV` (Linux) |
| `ClaimStdout` | `claim_stdout` -> `File` |
| `seccomp`, `denied`, `pretended`, `pretendedHere` | `linux/seccomp.rs`: `install`, `denied`, `pretended` (x86-64 adds chmod, chown, lchown) |
| `landlock`, `truncateLimited`, `gpuDevices` | `landlock`, `TRUNCATE_LIMITED`, `GPU_DEVICES` |
| `moreLimits` (FreeBSD) | `more_limits` in `unix_other.rs` |
| `keepPace` (Windows) | `keep_pace` (SetProcessInformation found at run time, as in Go) |
| `gamearchive` `confine` (Windows, `worker_windows.go`) | `confine_worker(&Limits)` (Windows only): `CreateJobObjectW` with `JOB_OBJECT_LIMIT_PROCESS_MEMORY` (`memory_mb`), `ACTIVE_PROCESS` = 1, `KILL_ON_JOB_CLOSE`, the current process assigned, the handle kept open; test `windows::tests::the_worker_job_has_its_limits` (compiles for Windows, did not run here) |
| `lowlabel.Folder` | `lowlabel::folder(&Path)` (Windows only; the module is empty elsewhere) |

## Tests

| Go test | Rust test |
|---|---|
| `TestSandboxRefusesNetworkAndPrograms` | `linux::tests::sandbox_refuses_network_and_programs` |
| `TestMemoryLimitCountsUseNotReservations` | `linux::tests::memory_limit_counts_use_not_reservations` |
| `TestFilterCoversThreadsAlreadyRunning` | `linux::tests::filter_covers_threads_already_running` |
| `TestLimitsHoldOnOtherThreads` | `linux::tests::limits_hold_on_other_threads` |
| `TestSandboxHasNoWayRound` | `linux::tests::sandbox_has_no_way_round` |
| `TestPrivateSharedMemoryIsPrivate` | `linux::tests::private_shared_memory_is_private` |
| `TestSharedMemoryIsOnlyForWhoAsks` | `linux::tests::shared_memory_is_only_for_who_asks` |
| `TestFreeBSDRunnerLimits` | `unix_other::tests::freebsd_runner_limits` (FreeBSD only) |
| `TestPrintingCannotReachTheProtocol` | `stdout_unix::tests::...` and `windows::tests::printing_cannot_reach_the_protocol` |
| lowlabel `TestFolderLabelsAFolderOfTheAccountsOwn` | `lowlabel::imp::tests::folder_labels_a_folder_of_the_accounts_own` (Windows) |
| lowlabel `TestFolderLabelsWhereTheAccountOnlyHasModify` | `lowlabel::imp::tests::folder_labels_where_the_account_only_has_modify` (Windows) |

Extra, new: `tests::address_limit_is_far_above_memory`, `unix_other::tests::apply_with_no_limits_succeeds`.

Linux tests start the test program again (like the Go ones) and skip where Landlock, `/dev/shm` or user namespaces are missing. The seccomp ones are for x86-64 and 64-bit Arm only, as in Go (32-bit Linux gets no filter, by design).

## Parity rows

`grep` of `hostsandbox/`, `sandbox/lowlabel` and `appcontrol/` in `parity/wittyplay.md` finds nothing. The matching rows are in `parity/system.md` (SYS-239, SYS-240, SYS-288, from the server's own copy of these): all `full` here, tested by the tests above (Linux tests run in CI).

## Differences from the Go

- `confine` restarts the program with `exec` like Go, but with `Command::exec` and the marker set only in the new environment; the marker is removed from the restarted process with `remove_var` (called at the start, before the runner spawns threads).
- No `LockOSThread`: Rust threads are 1:1, so the calling thread is the one that is boxed.
- `claim_stdout` uses `F_DUPFD_CLOEXEC` (one call) instead of dup plus close-on-exec under a fork lock.

## Gaps

- Linux tests and the FreeBSD test were checked only by compiling (`cargo check`/`clippy --all-targets` for `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc` and the macOS host); no Linux machine or Docker daemon was available, so they run first in CI. `aarch64-unknown-linux-gnu` is not installed here, so the arm64 filter was not cross-checked.
- Windows tests compile but did not run.
