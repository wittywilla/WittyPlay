# wittyplay-check

Port of Go `cmd/wittyplay-check` (`main.go`, `check.go`, `report.go`, `smoke.go`, `unpack.go`, `peak_unix.go`,
`peak_windows.go`, `check_test.go`). The Go files are deleted. The crate `crates/wittyplay-check` is a library
(`wittyplay_check`, with `main_with(&[String]) -> ExitCode`) and a thin `wittyplay-check` binary: the binary calls
`wittyplay_archive::worker_main()` first (so a game inside an archive is unpacked in the same boxed-in worker the server
uses), then `main_with`.

It plays real games headlessly, with the real runner started by `wittyplay_stream::runner::start_runner` (the function the
sessions use), and writes `results.jsonl`, `summary.txt`, `shots/` and `sheets/` to a report folder outside any git
checkout. Flags, the report's field names (camelCase, the same `omitempty` fields left out), the outcomes, the warnings
and the summary's words are the Go tool's. A report written by either tool reads in the other (`-continue` reads it).

## Go name to Rust name

| Go | Rust |
|---|---|
| `main` + `flag` | `main.rs`, `config::parse` (`-name value`, `-name=value`, `--name`, a bare boolean is true, flags end at the first game) |
| `config` | `config::Config` |
| `-load-timeout`, `-hang` durations (`2m`, `90s`) | `duration::parse`, and `duration::show` writes them as Go does (`2m0s`) |
| `run` | `run::run` |
| `job`, `coreRef`, `safely` | `check::Job`, `check::CoreRef`, `run::safely` (`catch_unwind` turns a panic into a `tool-error` result) |
| worker goroutines and the results channel | `std::thread::scope` workers pulling from an atomic index, one `mpsc` channel, the main thread is the one writer |
| `installAll` | `install::install_all`, which uses `Manager::install` |
| `coresToTry` | `run::cores_to_try` |
| `findGames`, `listedFiles` | `games::find_games`, `games::listed_files` |
| `outsideRepo` | `games::outside_repo` |
| `findRunner` | `games::find_runner` (the runner beside this program, or `-runner`) |
| `Result`, `Outcome*`, `key`, `warn` | `result::CheckResult`, `OUTCOME_*`, `CheckResult::key`, `CheckResult::warn` |
| `proc` (mutex, channels, goroutines) | `proc::Shared` behind `proc::Proc = Arc<Shared>`: one `Mutex` and one `Condvar` stand in for every channel (`readyCh`, `state`, `capCh`, `done`, `exited`); a reader thread for the runner's output, one for its error stream |
| `start` | `proc::start` (`runner_args` and `traits().gpu` from `wittyplay-core`, as a session) |
| `proc.read`, `video`, `audio`, `tickLocked` | `Shared::read_messages`, `video`, `audio`, `Inner::tick` (frames hashed with a fast 64-bit hash instead of `maphash`) |
| `ipc.Write`, `ipc.NewReader`, `ParseVideo` | `wittyplay_ipc::write`, `Reader`, `parse_video` |
| `send`, `pause`, `press`, `touch` | `Shared::send`, `pause`, `press`, `touch` |
| `capture`, `quiesce`, `requestState` | `Shared::capture`, `quiesce`, `request_state` |
| `play`, `script`, `taps` | `Shared::play`, `SCRIPT`, `TAPS` |
| `stateCheck` | `Shared::state_check` and `replay`; the result is a `StateRun` (the state, the pictures after it, the first error) |
| `match`, `bestMatch` | `proc::match_frames`, `proc::best_match` |
| `crashReason`, `crashText`, `firstLine`, `truncate` | `Shared::crash_reason`, `proc::crash_text`, `first_line`, `truncate` (cuts on a character boundary) |
| `fill` | `Shared::fill` |
| `checkGame` | `check::check_game` (`play_game` does the work, `check_game` times it) |
| `classify` | `check::classify` |
| `gameOptions` | `check::game_options` (`wittyplay_core::traits::start_options`) |
| `resumeCheck` | `check::resume_check` |
| `writeShot`, `tracePicture`, `toImage`, `writePNG` | `check::write_shot`, `trace_picture`; the picture comes from `wittyplay_stream::frames::encode_png` |
| `screenColors`, `countColors` | `proc::screen_colors`, `proc::count_colors` |
| `smokeCheck` | `smoke::smoke_check` |
| `unpack`, `unzip`, `un7z`, `bestGame`, `isArchive` | `unpack::unpack`: `wittyplay_archive::Cache::acquire`, which lists, chooses the game and unpacks in the worker (every format the server reads, not only zip and 7z) |
| `removeAll` | `check::Work`, a `tempfile::TempDir` whose drop tries again for five seconds |
| `openReport`, `writeSummary`, `counts` | `report::open_report`, `write_summary`, `counts` |
| `makeSheets`, `readPNG`, `fit` | `report::make_sheets`, `read_png`, `fit` (the `png` crate) |
| `peakMB` (`peak_unix.go`, `peak_windows.go`) | `wittyplay_hostsandbox::peak::usage(pid)`; see below |
| `RunnerArgs`, `Traits`, `Pad`, `StartOptions`, `RefusalForCore`, `Consoles`, `ByID`, `Accepts` | `wittyplay_core`: `runner_args`, `traits`, `controls::pad_for`, `start_options`, `encrypted::refusal_for_core`, `consoles::all`, `by_id`, `Console::accepts` |
| `cores.Manager{Dir, Extra, System}` | `wittyplay_cores::Manager` with `extra = Some(vec![])` and `system` set |
| `stream.StartRunner` | `wittyplay_stream::runner::start_runner`, `kill_runner` |

## Memory and processor time (`peak_unix.go`, `peak_windows.go`)

`unsafe_code = "deny"` holds for this crate. The Windows call (`GetProcessMemoryInfo`, `GetProcessTimes`) needs unsafe, so it
is a small function in `wittyplay-hostsandbox` (which allows it, with a SAFETY comment on each block): `peak::usage(pid) -> Usage
{ peak_mb, cpu_seconds }`. The crate's `windows-sys` gets one more feature, `Win32_System_ProcessStatus` (no new package in
`Cargo.lock`).

- Linux: `VmHWM` from `/proc/<pid>/status` (as Go did) and the process's user and system time from `/proc/<pid>/stat`.
- Windows: `PeakPagefileUsage` (the committed peak, as Go did) and `GetProcessTimes`.
- Other Unix (macOS): no peak (0, as Go reported), and processor time from `ps -o cputime=`.

Go read the processor time from the finished process's `ProcessState` after it exited. Rust's standard library gives no
resource usage for a child, so the tool reads it from the live process at the moment it reads the peak (just before it asks the
game to quit). `cpuPercent` is that time over the time since the runner started, so it leaves out the few moments of the quit.

## Install

Go's `-install` called `cores.Manager.Install`, which downloaded and placed the file itself. The Rust installer hands a
download to the server's host (`NativeVerify`) and fetches through an HTTP client the caller supplies (`Fetch`). This tool has
no host, so `install.rs` supplies both: `Net` (the module's `ureq` client with the `ring` TLS provider, redirects followed by
hand and each one shown to the installer, which refuses any that leave the download host) and `PlaceInto`, which moves the
checked file into the cores folder. Downloads wait in `cores-dir/downloads`, and the install record is written there. The
build the release pinned is still checked by `Manager::install` before anything is placed.

## Go test to Rust test

| Go test | Rust test (`src/tests.rs`) |
|---|---|
| `TestScreenColours` | `screen_colours` |
| `TestAnEncryptedGameIsRefusedNotFailed` | `an_encrypted_game_is_refused_not_failed` |
| `TestBestMatchLinesUpRecordings` | `best_match_lines_up_recordings` |
| `TestReportFolderMustBeOutsideACheckout` | `report_folder_must_be_outside_a_checkout` |
| `TestPlayLoneBinIsRefusedNotFailed` | `play_lone_bin_is_refused_not_failed` |

New tests: `a_result_keeps_the_go_field_names` (every report field name, which are left out when empty, and a round trip),
`durations_read_and_write_as_go_does`, `the_command_line_reads_like_gos`, `a_cue_sheet_hides_the_tracks_it_names`, and two that run
the tool end to end on `wittyplay-fakecore` in the real runner: `a_game_is_played_end_to_end` and
`a_core_is_smoke_checked_end_to_end`. Like `wittyplay-stream`'s tests, they build the runner and the fake core with `cargo
build` (or take the runner from `WITTYPLAY_TEST_RUNNER`) and, when that cannot be done, print `skipped: <why>` and pass.

## Behaviour changed on purpose

- `QuitMs` is the time the quit took. In Go a `defer` set it when the whole check returned, so it also counted the
  classification and the restart check.
- `-7z` is gone: archives are unpacked by `wittyplay-archive` (pure Rust, no program on the PATH), which reads zip, 7z, rar,
  tar, gz, bz2, xz and zst, and picks the game (a list of discs before a cue sheet, the file named like the archive, and so on)
  as the server does. Later volumes of a split archive are not listed as games.
- Report `formats` are sorted (Go listed them in map order).
- A folder named `bios` or `system` is skipped only below the folders given, not when it is one of them.
- A game list entry is read through `std::path::absolute`, so `..` stays in the name (Go's `Abs` cleaned it).

## Gaps

- The sandbox notes Go logged at warning level (through `slog`) are not shown: nothing in this crate installs a `tracing`
  subscriber, and no subscriber crate is in `Cargo.lock`.
- No peak memory on macOS, and no processor time for a runner that was already gone when the tool looked (a crash).
- The 30 minute limit on the whole of `-install` is not kept; each download still has the installer's five minute limit.
- `docs/GAMING.md`, which the Go tool's help pointed to, is not in this tree.
- Nothing here was compiled on the machine it was written on (the build is on the Windows PC): the first build may need a small
  fix for a signature.
