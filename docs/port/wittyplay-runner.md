# wittyplay-runner

Port of Go `host/`, `testcore/testcore.go` and `cmd/wittyplay-game-runner/`: the program that runs one game. A library
(`wittyplay_runner`) holds the loop, and the `wittyplay-game-runner` binary wraps it in a process.

## Go names to Rust names

| Go | Rust |
|---|---|
| `host.Run(in, out, open)` | `host::run(input, out, &mut Open) -> Result<(), RunError>` |
| `host.Open` (`func(Load, Handlers) (Engine, error)`) | `host::Open`: returns `Result<Box<dyn Player>, String>` |
| engine type assertions (`Renderer()`) | `Player: Engine` adds `renderer()` and `load_save_ram()`; the other abilities are the `Engine` trait's optional methods |
| `io.EOF` from the reader | `RunError::Eof` (not told to the module, as in Go) |
| `runner` | `runner::Runner` (an `Rc` on the core thread; the cross-thread parts are `Arc<Pads>`, `Arc<Mutex<Point>>`, `Arc<Out>`, `Arc<FrameSender>`) |
| `runner.handlers()` and `control.wrap` | `Runner::handlers()`: the gates (`drop_video`, `drop_audio`, `quiet`, `rewinding`) are `Cell`s in `runner::Gates` |
| `frameSender`, `sendFrame`, `send`, `writeE` | `sender::FrameSender`, `Out::send_frame`, `Out::send`, `Out::write_err` |
| `pads` | `pads::Pads` (a `Condvar` stands in for the `pressed` channel) |
| `control` | `control::Control`; methods take the engine (`&mut dyn Engine`) as an argument |
| `framePeriod`, `plugInDevices`, `waitForFrame` | `host::frame_period`, `host::plug_in_devices`, `host::wait_for_frame` |
| `audioRate`, `thinAudio` | `Runner::audio_rate`, `Runner::thin_audio(samples, sink)` (no allocation) |
| `rewindBuffer` | `rewind::RewindBuffer` |
| `stampFrame`, `stampCell`, `StampBits`, `StampColours` | `stamp::stamp_frame`, `stamp_cell`, `STAMP_BITS`, `STAMP_COLOURS` |
| `testcore.Core` | `testcore::TestCore`, the engine for load core `builtin:test` |
| `main.go` flags | `cli::parse_flags` (`-name`, `--name`, `-name=value`, `-name value`), `cli::main` |
| `hello.go` (`init`) | `cli::hello`, `cli::hello_line`; it reads `witty.json` (embedded) and says `{"api":7,"module":"wittyplay","version":...}` |
| `boundedClose` | `cli::BoundedClose`, which also forwards every `Engine` method |

## Behaviour kept exactly

- The binary's order: `confine(&limits)`, then `claim_stdout()`, then `apply(&limits)` on the core thread (`on_core_thread`) before
  `Core::load`, then the protocol loop. `-probe-gpu` prints `gpu:`, `vendor:`, `version:`, `vram-mb:` (when known), `vulkan:`
  or `none: <why>`, syncs and exits 0.
- Pacing sleeps to the next frame (no busy loops). A press ends the wait only when the frame is the next one, speed is 1 and
  `noEarlyInput` is off. A machine more than five frames behind stops trying to catch up.
- Rewind, run-ahead, frame skip, speed (0.1 to 16), advance (0 to 60), shift (never more than a frame), display rate (10 to
  500 Hz, within 1% of the game's), early state (two frames, muted), 5 s battery check, audio thinning above 192 kHz, the
  64-command queue with input, pointer, touches and motion skipping it, and large pictures sent by a thread that keeps only the
  newest one.
- Rewind stays inside its memory (`RewindBuffer::new(bytes, steps)`: a state over half the memory is refused).

## Public API the stream and module crates call

```rust
use wittyplay_runner::{run, Open, Player, RunError};
use wittyplay_ipc::Load;

// In a process of its own (as the binary does), or on a thread in a test:
run(reader, writer, &mut |load: Load, handlers| -> Result<Box<dyn Player>, String> { /* make the engine */ })?;
```

A server starts the `wittyplay-game-runner` binary with `runner_args` (from `wittyplay-core`) plus `-save <dir> -memory-mb <n>`,
writes `Load` and the commands on its stdin and reads the messages from its stdout. `testcore::TestCore` is the game for
`Load{core: "builtin:test"}`.

## Go tests to Rust tests

`cargo test -p wittyplay-runner`: 44 unit tests and 1 integration test. They run on in-memory pipes (`tests/pipe.rs`, with no
buffer, as Go's `io.Pipe`), play no sound, need no graphics card and no game.

| Go | Rust |
|---|---|
| `TestFastForwardSendsNoMoreFramesThanNormal` ... `TestProbeSaysWhatsOfferedWithoutAGame` (control_test.go, 17) | the same names in snake case, in `tests/control.rs` |
| `TestLeavingBeforeTheFirstFrameKeepsTheState`, `TestShortTapReachesTheGame`, `TestLargeFramesNeverWaitOnTheServer` | `tests/host.rs` |
| `TestPreferredDeviceIsPluggedIn`, `TestRumbleOnlySaysWhatChanged` | `tests/input.rs` |
| `TestAFrameLastsAsLongAsTheScreenWantsWhenItsClose`, `TestTheScreenIsSetAndCleared` | `tests/pace.rs` |
| rewind_test.go (6) | `rewind::tests::*` (the 6, plus `varints_round_trip_as_go_writes_them`) |
| `TestTheNumbersInAPictureReadBack`, `TestAPictureTooSmallForTheStripIsLeftAlone` | `stamp::tests::*` (plus `the_known_colours_are_drawn_under_the_numbers`) |
| the rest of stamp_test.go (waits, thinned sound, shifts, pads) | `tests/stamp.rs` |
| `TestVirtualPadControlsAreTheServers`, `TestVirtualPadPlaysTheGame` | `tests/virtualpad.rs`; they read `testdata/virtual-pad.json`, which the web tests share |
| `TestHello` | `tests/hello.rs` (runs the built binary; the manifest is `witty.json`) |
| (new) | `cli::tests::{flags_read_as_go_reads_them, the_hello_is_the_manifests_words}` |

Go's hello test compared with `module.json` (API 6); the Rust one compares with `witty.json` (API 7, the `api` string read as a
number).

## Parity rows (`docs/plans/parity/wittyplay.md`)

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-472 (run-ahead turns itself off) | partly: the runner side; the setting is the module's | `tests::control::run_ahead_turns_itself_off_when_too_slow`, `a_busy_moment_leaves_run_ahead_on` |
| PLAY-514 (virtual gamepad) | partly: the runner takes the states and the test core plays them; the on-screen pad is the web kit's | `tests::virtualpad::virtual_pad_plays_the_game`, `virtual_pad_controls_are_the_servers` |
| PLAY-525 (rewind) | full for the runner | `tests::control::rewind_goes_back`, `rewind_gives_up_when_it_cant`, `rewind_backs_off_when_states_are_slow`, `rewind::tests::*` |
| PLAY-526 (run-ahead) | full for the runner | `tests::control::run_ahead_shows_the_future_and_keeps_the_present` |
| PLAY-527 (frame skip) | full for the runner | `tests::control::fixed_frame_skip_sends_one_in_so_many`, `automatic_frame_skip_keeps_a_game_going`, `which_frames_are_sent` |
| PLAY-528 (slow motion, fast-forward) | full for the runner | `tests::control::slow_motion_runs_slower`, `fast_forward_sends_no_more_frames_than_normal`, `a_speed_is_held_to_its_limits` |
| PLAY-529 (frame advance) | full | `tests::control::frame_advance_runs_exactly_that_many` |
| PLAY-531 (numbers on the picture) | partly: the stamp strip is here; the on-screen numbers are the web player's | `stamp::tests::the_numbers_in_a_picture_read_back` |
| PLAY-596 (manifest) | elsewhere: `witty.json`; the runner's hello reads it | `tests/hello.rs` |
| PLAY-598 (runner flags) | full for the flags and the sandbox order; the sandbox itself is `wittyplay-hostsandbox` | `cli::tests::flags_read_as_go_reads_them`, `tests/hello.rs` |
| PLAY-599 (hello) | full | `tests/hello.rs` |
| PLAY-669 (the command) | full | `tests/hello.rs`, `cli::tests::*` |

## Gaps

- **Battery saves go in but are not given to the core.** `Engine` has `save_ram() -> Option<Vec<u8>>` (a copy), and
  `wittyplay-libretro` has no way to write into the core's memory, so `CMD_SAVE_RAM` cannot reach a real core. The runner asks
  `Player::load_save_ram` (the test core takes it). When it is refused, the runner sends no `MSG_SAVE_RAM` for the rest of the
  session, so a saved game is never overwritten by an empty one. The fix is an `Engine::load_save_ram` (or a setter on `Core`
  in `wittyplay-libretro`), then `cli::BoundedClose` forwards it.
- `testcore/fakecore/` (Go, the hostile core variants for the stream's probe tests) is kept: `wittyplay-fakecore` has the working
  core only. The stream's porter needs the variants (crash, hang, missing symbols, wrong API, hostile names) added to it, then
  `testcore/fakecore/` can go.
- A half-read message header is `RunError::Eof` here; Go told the module `unexpected EOF`. Only a dying pipe shows it.
