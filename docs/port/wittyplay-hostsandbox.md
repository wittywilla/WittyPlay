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
