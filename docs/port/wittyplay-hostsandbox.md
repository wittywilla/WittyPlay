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
| stream `prepareSandbox` / `lockDown` / `killRunner` / `privateSharedMemory` / `gamesPlaying` (the server's side of boxing a runner in) | `runbox::{confine_child, spawn, kill_tree, lock_down, games_playing, namespaces_allowed}`, `Boxed`, `Job`, `LOW_INTEGRITY_ENV`, `lower_integrity` (Windows); see below |
| `lowlabel.Folder` | `lowlabel::folder(&Path)` (Windows only; the module is empty elsewhere) |

## The server's side: `runbox`

The stream crate may not use unsafe code, so what Go's `stream` did when it started a runner is here, as small functions the stream crate calls (`sandbox::command`, `runner::start_runner`, `kill_runner`, `gpu::probe_gpu`):

- Linux (`runbox_linux.rs`): `confine_child(&mut Command, want_private_shm)` does what Go's `SysProcAttr` did, in the child between `fork` and `exec`: `PR_SET_PDEATHSIG` with `SIGKILL` (and the check that the parent hasn't already gone), its own process group (`process_group(0)` = `Setpgid`), `CLONE_NEWUSER | CLONE_NEWNET | CLONE_NEWIPC` with the account mapped to itself and setgroups denied, and for a private shared memory folder also `CLONE_NEWNS` and `CAP_SYS_ADMIN` as an ambient capability (made inheritable with `capset`, then `PR_CAP_AMBIENT_RAISE`). Go used `clone` flags and wrote the id maps from the parent; here the child calls `unshare` and writes its own maps (allowed for one mapping of its own ids). Whether user namespaces are allowed is tried once in a forked child (`namespaces_allowed`), as Go tried one. This is not `unshare --keep-caps`. `spawn(cmd)` starts the child from a thread that lives as long as the process, because the parent-death signal follows the thread that started the child (Go had that trap too; here a pool thread going idle would have killed a game).
- Unix: `kill_tree(pid)` is `kill(-pid)` then `kill(pid)` with `SIGKILL`, no `kill` program; a pid of 0 or 1 does nothing.
- Windows (`runbox_windows.rs`): `lock_down(pid, memory_mb)` makes the job object Go made: `KILL_ON_JOB_CLOSE | PROCESS_MEMORY | ACTIVE_PROCESS (1) | DIE_ON_UNHANDLED_EXCEPTION`, no breakaway, the runner assigned; the `Job` it returns keeps the handle (closing it kills the runner) and every failed step comes back as an error to log, the others still apply. `kill_tree` is `TerminateProcess` (the job takes children along). `games_playing(n)` raises this process to above normal while a game plays and puts it back, remembering what it was.
- Windows low-integrity token: Go gave the child a token with `CreateProcessAsUser`, which `std::process::Command` can't do. Instead the server labels the save folder (`lowlabel::folder`) and sets `LOW_INTEGRITY_ENV=1` in the runner's environment only when that worked, and `apply` then runs `lower_integrity()` (the runner lowers its own token to the low label, `S-1-16-4096`) first thing, before any core is loaded. Same token and same limits; the difference is that the runner's own start-up code runs before it is lowered (nothing from a core).
- Elsewhere nothing is added; `confine_child` still gives macOS and the BSDs their own process group.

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

| `TestATracedRunnerKeepsRunning` | `runbox::darwin_tests::a_traced_runner_keeps_running` (macOS; the traced child does a `PT_TRACE_ME` and runs two seconds in a runner's environment) |
| `TestWindowsSandbox` | `windows::tests::a_runner_may_only_write_to_its_save_folder_and_start_nothing` (Windows; compiles, not run here) |
| `TestStartingARunnerLeavesNoHandleBehind` | `runbox_windows::tests::starting_a_runner_leaves_no_handle_behind` (Windows; not run here) |
| `kill_test` | `runbox::unix_tests::killing_a_runner_ends_what_it_started`, `a_pid_of_zero_or_one_kills_nothing`; Windows `runbox_windows::tests::kill_tree_ends_a_process`, `the_job_ends_the_runner_when_it_is_closed` |
| (new) | `runbox::linux_tests::a_runner_gets_fresh_namespaces_and_only_asked_for_capabilities`, `a_runner_outlives_the_thread_that_asked_for_it` (Linux; not run here), `runbox_windows::tests::priority_goes_up_while_games_play_and_back` |

Extra, new: `tests::address_limit_is_far_above_memory`, `unix_other::tests::apply_with_no_limits_succeeds`.

Linux tests start the test program again (like the Go ones) and skip where Landlock, `/dev/shm` or user namespaces are missing. The seccomp ones are for x86-64 and 64-bit Arm only, as in Go (32-bit Linux gets no filter, by design).

## Parity rows

`grep` of `hostsandbox/`, `sandbox/lowlabel` and `appcontrol/` in `parity/wittyplay.md` finds nothing. The matching rows are in `parity/system.md` (SYS-239, SYS-240, SYS-288, from the server's own copy of these): all `full` here, tested by the tests above (Linux tests run in CI).

## Differences from the Go

- `confine` restarts the program with `exec` like Go, but with `Command::exec` and the marker set only in the new environment; the marker is removed from the restarted process with `remove_var` (called at the start, before the runner spawns threads).
- No `LockOSThread`: Rust threads are 1:1, so the calling thread is the one that is boxed.
- `claim_stdout` uses `F_DUPFD_CLOEXEC` (one call) instead of dup plus close-on-exec under a fork lock.

## Gaps

- The `runbox` Linux and Windows code was written, type-checked and linted for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc` (`cargo clippy --all-targets --target ...`), but its tests did not run: no Linux machine, no Docker daemon, no Windows machine here. They run first in CI.

- Linux tests and the FreeBSD test were checked only by compiling (`cargo check`/`clippy --all-targets` for `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc` and the macOS host); no Linux machine or Docker daemon was available, so they run first in CI. `aarch64-unknown-linux-gnu` is not installed here, so the arm64 filter was not cross-checked.
- Windows tests compile but did not run.

# sandbox/host (the emulator on this machine's own desktop)

Ports Go `sandbox/host/` (host.go, platform_darwin.go, platform_windows.go, platform_other.go and their tests) into `src/host/`, behind the **non-default cargo feature `runtime`**. The runner and the archive worker link this crate for the process's own limits and must keep default features off: they then pull in no tokio, no emulator list and no container types. The `wittyplay` module crate depends on it with `features = ["runtime"]`.

## Public API (feature `runtime`)

`host::Host::new(dir)` is a `wittyplay_docker::Runtime`; a spec for it is made with `Request{host: true, ..}`, and `Lifecycle::start(&spec)` runs it. Extra methods the session needs: `input(id, msg)` (player input: keys, pointer, bitrate request) and `release_input(id)` (let go of every key when the player leaves). `permissions()` (macOS: Screen Recording and Accessibility, names `PERM_SCREEN_RECORDING` and `PERM_ACCESSIBILITY`), `missing()` (what the machine lacks, in words), `ffmpeg`/`look` fields. Also `plan_for(&Spec) -> Plan`, `encoder_args(...)`, `encoders()` and (macOS) `profile(app, save, cache)`.

## Names

| Go | Rust |
|---|---|
| `host.Runtime{Dir, FFmpeg, Log, Look}` | `host::Host{dir, ffmpeg, look}` (logging goes through `tracing`) |
| `Permission`, `PermScreenRecording`, `PermAccessibility`, `permissionFix`, `logPermissions` | `Permission`, `PERM_SCREEN_RECORDING`, `PERM_ACCESSIBILITY`, `permission_fix`, `log_permissions` |
| `plan`, `planFor`, `within`, `settingsEnv` | `Plan`, `plan_for`, `within`, `settings_env` |
| `EncoderArgs`, `Encoders` | `encoder_args`, `encoders` |
| `paceAudio` | `pace_audio` (tokio interval, 10 ms pieces, silence fill, drops sound over 250 ms behind) |
| `game`, `startGame`, `stream`, `endedAtOnce`, `processorEncodes`, `setBitrate` (800..50000) | `Game`, `start_game`, `Game::stream`, `ended_at_once`, `Game::processor_encodes` (`fall_back_to_processor`), `Game::set_bitrate` |
| `Agent.Sink` set once the window exists | a `LateSink` over `Arc<Mutex<Option<Box<dyn Sink>>>>`, set when the window is found |
| `Input`, `ReleaseInput` | `Host::input`, `Host::release_input` |
| `startEncoder`, `capture` interface | `start_encoder`, `platform::Capture` trait |
| `Profile`, `sbpl`, `realPath`, `userCacheDir` (macOS) | `profile`, `sbpl`, `real_path`, `user_cache_dir` |
| macOS ScreenCaptureKit, `CGEventPostToPid`, `CGWindowListCopyWindowInfo` through purego | the same calls through `objc2`/`block2` and `extern "C"` CoreGraphics/CoreFoundation/CoreMedia/CoreVideo (`platform/macos.rs`) |
| Windows job object, low-integrity token, `ddagrab`, WASAPI loopback, `SendInput` | `platform/windows.rs` with `windows-sys`; `lowlabel::folder` for the save folder |
| `platform_other.go` (`unsupported()`, `errHere`) | `platform/other.rs` with the same message |

Every restriction of the Go is kept. macOS: the same `sandbox-exec` profile (no network but a loopback bind, no program but the emulator's folder, writes only to the save folder and the per-user cache folder), a process group per emulator. Windows: a low-integrity primary token, the job object (`KILL_ON_JOB_CLOSE`, `DIE_ON_UNHANDLED_EXCEPTION`, job memory, active-process and a hard CPU cap) with the process started `CREATE_SUSPENDED` and assigned before it runs a single instruction, and an explicit inherit-handle list so only the log and `NUL` handles reach the emulator.

## Tests

| Go test | Rust test |
|---|---|
| `TestPlanTurnsContainerPathsIntoThisMachines` | `host::tests::plan_turns_container_paths_into_this_machines` |
| `TestPlanRefusals` | `host::tests::plan_refusals` |
| `TestEncoderArgs` | `host::tests::encoder_args_for_this_machine` |
| `TestAGraphicsCardsEncoderThatEndsAtOnceGivesWayToTheProcessor` | `host::tests::a_graphics_cards_encoder_that_ends_at_once_gives_way_to_the_processor` |
| `TestProfileOnThisMac` (macOS) | `host::profile_tests::profile_on_this_mac` (runs the real `sandbox-exec`: write only in the save folder, loopback UDP bind allowed, no dial to a local listener or off the machine, quote injection escaped) |
| `TestProfileHelper` (macOS) | `host::profile_tests::profile_helper` |
| (new) | `host::tests::logs_are_the_tail_of_the_file`, `host::tests::the_runtime_refuses_what_isnt_its_own`, Windows: `arguments_are_quoted_for_the_command_line`, `the_resampler_keeps_48k_as_it_is_and_steps_44k`, `extended_keys_are_flagged` |

## Parity rows

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-483 `docker.runtime` (this Mac with sandbox-exec; this Windows PC with a job object) | full for the runtime; the setting is in `wittyplay-docker` | `host::tests::plan_turns_container_paths_into_this_machines`, `host::profile_tests::profile_on_this_mac` |

## Gaps

- Windows and the macOS ScreenCaptureKit capture compile (checked for `x86_64-pc-windows-msvc` and macOS) but were not run with a real emulator here, as in the Go ("compiled, not run"). The macOS `sandbox-exec` profile is run for real by the profile test.
- Windows audio: Go passed the sound to FFmpeg as `pipe:3` via `ExtraFiles`, which Windows does not support. The Rust sends it through a named pipe (`\\.\pipe\wittyplay-audio-<pid>-<n>`) that FFmpeg opens by name.
- Windows signalling asks the largest window to close (`WM_CLOSE`) and kills through the job, as in the Go.
- The `runtime` feature gates the whole host runtime; the platform stub for other systems keeps the Go's "runs in the local sandbox" message.
