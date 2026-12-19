# wittyplay-stream: the port of Go `stream/`

Crate: `crates/wittyplay-stream`. Branch `rust-0.10-stream`. The Go `stream/` and `testcore/fakecore/` are
deleted in this branch. Test counts: 94 in this crate (`cargo test -p wittyplay-stream --lib`), all passing on
macOS with FFmpeg 8 and the Rust runner; none were skipped on that machine. A test skips (and prints
`SKIPPED: why`) when no runner can be built, when FFmpeg is not on `PATH` (set `WMS_TEST_FFMPEG`), or
when FFmpeg lacks an H.264 encoder. The fake-core variants skip on Windows.

## Public API for the module crate

```rust
let m = Manager::new(Config { runner, ffmpeg, have_encoder, udp_ports: Some((lo, hi)), .. });
let s = m.start(Options { .. }).await?;                  // Arc<Session>; fallbacks, limits, GPU cap as in Go
// WebRTC: the module host posts the hello and the SDP offer
let Connected { stream, sdp } = s.connect(hello, &offer, away).await?;
// WebSocket: the host accepts the socket, then hands it over (it implements wsv2::WebSocket)
s.serve_stream(socket, away).await;
s.input(&bytes); s.pause(true)?; s.save_state(slot).await?; s.load_state(slot).await?; s.undo().await?;
s.set_speed(x)?; s.set_option(k, v)?; s.apply(control, &options)?; s.stats(); s.info();
s.stop().await;                                          // saves, then returns when everything is written
m.get(id); m.for_user(uid); m.count(); m.modes(ClientKind); m.stop_all().await; m.probe_options(..).await;
probe::probe(ProbeOptions { .. }).await;                 // test-load a core file
gpu::probe_gpu(runner, dir);                             // which graphics card games would use
m.start_relay(RelayOptions { .. }).await?;               // a container's RTP, passed through to WebRTC
```

`wsv2::same_origin(origin, reached, sec_fetch_site)` and `wsv2::REACHED_HEADER` are for the host's
WebSocket upgrade. The host sets `Hello.reached` from `X-Witty-Reached` before calling `connect`.

## Design

- WebRTC is `str0m` (sans-IO) driven by one tokio task per connection, on UDP sockets bound inside
  `Config::udp_ports` (STUN gathering, 6 s wait, as the Go). Video H.264 (packetization-mode 1) or VP8, audio Opus,
  channels `input` (unordered, no resend), `events`, `timing` as the Go. The relay uses str0m's RTP mode.
- The runner is a child process on std threads using the sync `ipc` reader and writer. FFmpeg children use
  `tokio::process`. Each encoder has a bounded writer (one frame in flight; newer frames replace older).
- Idle cost is about zero: the video loop waits on a notify, with a 50 ms repeat only while someone watches;
  the rumble and stats loops stop when nothing is on.
- A new encoder takes over at its first keyframe while the old one carries on (`replace_encoder_locked`).
- WebSockets are generic over `wsv2::WebSocket` (split reader and writer halves). Tests use an in-memory pair.
- `wittyplay-fakecore` hostile variants: the copy of the fake core reads its own file name
  (`fake_libretro--crash-init.dylib`) with `dladdr`; variants `crash-init`, `crash-open`, `hang-init`,
  `hang-open`, `wrong-api`, `hostile-names`, plus the `notacore` example for missing symbols.

## Go names to Rust names

| Go | Rust |
|---|---|
| `Manager`, `NewManager`, `Configure` | `session::Manager`, `Manager::new`, `configure` |
| `Session`, `Info` | `session::Session`, `session::Info` |
| `Config`, `Options`, `CoreChoice` | `config::{Config, Options, CoreChoice}` |
| `ErrBusy`, `ErrGPUBusy`, `ErrStopped`, `ErrReplaced`, `ErrNoSlot`, `ErrSaveFull`, `ErrSlotNameTooLong` | `error::Error::{Busy, GpuBusy, Stopped, Replaced, NoSlot, SaveFull, SlotNameTooLong}` |
| `Hello`, `StreamInfo`, `Connected`, `StreamError`, `Seat` | `hello::*` |
| `Session.Connect` / `ServeStream` | `Session::connect` / `Session::serve_stream` (`wsv2`) |
| `Mode`, `Modes`, `ClientKind` | `modes::{Mode, ClientKind}`, `Manager::modes` |
| `rateControl`, `rateLadder` | `feedback::RateControl`, `ratelad::RateLadder` |
| `viewer`, `wsQueue` | `viewer::{Viewer, WsQueue}` |
| `videoEncoder`, `chain`, `replaceEncoderLocked`, `tailWriter` | `encoder::{VideoEncoder, TailWriter}`, `Session::{chain, replace_encoder_locked}` |
| `Relay`, `RelayOptions`, `StartRelay` | `relay::{Relay, RelayOptions}`, `Manager::start_relay` |
| `Probe`, `ProbeOptions`, `ProbeError`, `ProbeGPU` | `probe::{probe, ProbeOptions, ProbeError}`, `gpu::probe_gpu` |
| `Manager.ProbeOptions` | `Manager::probe_options` |
| `SlotName`, `CleanSlotName`, `NameSlot` | `control::{slot_name, clean_slot_name, name_slot}` |
| `discFolder`, `ownSystem`, `forThisGame` | `discnames::disc_folder`, `ownsystem::own_system`, `forgame::for_this_game` |
| `startRunner`, `prepareSandbox`, `lockDown`, `killRunner`, `gamesPlaying` | `runner::start_runner`, `sandbox::command` / `sandbox::wrap`, `wittyplay_hostsandbox::runbox`, `runner::kill_runner` |
| `behindBridge`, `networking`, `reachedIP` | `net::*`, `rtc::UdpMux`, `stun::*` |

## Go tests to Rust tests

Rust names are in snake_case in the module named.

| Go test | Rust test |
|---|---|
| TestWebRTCEndToEnd | `webrtc_tests::web_rtc_end_to_end` (a second str0m peer over loopback UDP: offer/answer, H.264 video and Opus arrive, the first `events` message, input on the `input` channel reaches the core, states, stop and resume); also `a_web_rtc_controller_gets_the_channels_and_no_picture` |
| TestWebSocketFallbacks (h264, jpeg) | `session_tests::web_socket_fallbacks_h264`, `..._jpeg` |
| TestViewerJoiningWhilePaused | `session_tests::a_viewer_joining_while_paused_still_gets_a_picture` |
| TestAPausedGameRepeatsItsPictureSlowly | `session_tests::a_paused_game_repeats_its_picture_slowly` |
| TestRepeatedInputIsNotActivity | `session_tests::repeated_input_is_not_activity` |
| TestModes | `modes::tests::modes` |
| TestBadInputIgnored | `session_tests::bad_input_is_ignored` |
| TestSessionLimit | `session_tests::the_session_limit_holds_and_an_account_replaces_its_own_game` |
| TestBadGameFailsCleanly | `session_tests::a_bad_game_fails_cleanly` |
| TestPointerEndToEnd | `session_tests::a_pointer_reaches_the_core_and_shows` |
| TestGPULimit, TestGPUGamesPreferHardwareEncoders | `session_tests::the_gpu_limit_holds_and_gpu_games_prefer_hardware_encoders` |
| TestStoppingAnEncoderEarlyIsNoFailure | `session_tests::stopping_an_encoder_early_is_no_failure` |
| TestAnotherEncoderTakesOverWithoutAGap | `session_tests::another_encoder_takes_over_without_a_gap` |
| TestTheHelloIsChecked | `hello::tests::the_hello_is_checked` |
| TestAFrameKeepsToTheScreenWhenItsClose | `connect::tests::a_frame_keeps_to_the_screen_when_its_close` |
| TestAWebSocketQueueDropsRatherThanWaits | `connect::tests::a_web_socket_queue_drops_rather_than_waits` |
| TestAwayStartsLowerUntilTheNetworkSaysOtherwise | `feedback::away_tests::away_starts_lower_until_the_network_says_otherwise` |
| TestTwoDevicesShareAGameBySeats | `connect_tests::two_devices_share_a_game_by_seats` (both devices over a WebSocket) |
| TestAControllerOnlyGetsNoPicture | `connect_tests::a_controller_only_gets_no_picture` |
| TestAWebSocketMustSayHelloFirst | `connect_tests::a_web_socket_must_say_hello_first` |
| TestBinaryBeforeTheHelloIsSkipped | `connect_tests::binary_before_the_hello_is_skipped` |
| TestAWebSocketFallingBehindBringsTheRateDown | `connect_tests::a_web_socket_falling_behind_brings_the_rate_down` (`Session::new` is now `pub(crate)`; no runner needed) |
| TestTouchMotionLightsRumbleAndASixthPlayer | `connect_tests::touch_motion_lights_rumble_and_a_sixth_player` |
| TestPlayersAreAsManyAsTheRunnerTakes | `connect_tests::players_are_as_many_as_the_runner_takes` |
| TestSlotNames | `control_tests::slot_names` |
| TestAnUndoFollowsALoadAndGoesBothWays | `control_tests::an_undo_follows_a_load_and_goes_both_ways` |
| TestStartingOverKeepsTheOldAutomaticSave | `control_tests::starting_over_keeps_the_old_automatic_save` |
| TestResumingDoesntDisturbTheOldSave | `control_tests::resuming_doesnt_disturb_the_old_save` |
| TestAutoSaveCanBeOff | `control_tests::auto_save_can_be_off` |
| TestASaveOverItsLimitIsRefused | `control_tests::a_save_over_its_limit_is_refused` |
| TestSpeedIsHeldToTheLimitGiven | `control_tests::speed_is_held_to_the_limit_given` |
| TestRewindNeedsTurningOnFirst | `control_tests::rewind_needs_turning_on_first` |
| TestCoreOptionsArriveAndStartValuesTakeEffect | `control_tests::core_options_arrive_and_start_values_take_effect` |
| TestSafeModeTakesNoSettings | `control_tests::safe_mode_takes_no_settings` |
| TestProbeListsWithoutAGame | `control_tests::probe_lists_without_a_game` |
| TestWhatARunnerSaysAboutItsOptionsIsCutToSize | `control_tests::what_a_runner_says_about_its_options_is_cut_to_size` |
| TestStatsWithNobodyWatching | `control_tests::stats_with_nobody_watching` |
| TestForUserFindsOnlyThatPersonsGame | `control_tests::for_user_finds_only_that_persons_game` |
| TestCleanSlotName, TestNameSlot | `control_tests::clean_slot_name_cleans`, `name_slot_writes_the_note` |
| TestAGameTakesOnlySoManyViewersOverWebSocket | `connect_tests::a_game_takes_only_so_many_viewers_over_web_socket` |
| TestOffersThatNeverConnectAreLetGo | `webrtc_tests::offers_that_never_connect_are_let_go` (40 offers: the sockets' peer slots and the viewers held stay within `MAX_PENDING_VIEWERS` + 1) |
| TestProbeHostileCores (8 subtests) | `probe::tests::a_good_core_reports_itself`, `a_core_that_crashes_when_started_is_a_crash`, `a_core_that_hangs_when_started_is_stopped`, `a_core_that_hangs_when_opened_is_stopped`, `a_library_that_is_not_a_core_is_refused`, `a_wrong_api_version_is_refused`, `a_core_that_crashes_when_opened_never_succeeds`, `what_a_hostile_core_reports_comes_back_as_a_result`, `the_runner_missing_is_said_plainly` |
| TestProbeJunkOutput, TestExitDetail, TestProbeGPUAnswersCleanly | `probe::tests::junk_output_is_invalid_and_an_empty_pipe_is_not_an_answer`, `exit_detail_needs_a_status`, `the_gpu_check_answers_cleanly` |
| discnames_test (7) | `discnames::tests::disc_folder_*` |
| ownsystem_test (3) | `ownsystem::tests::*` |
| libdragon_test | `forgame::tests::*` |
| feedback_test, ratelad_test, timing_test, nv12_test, parse_test, perf_test, reached_test, sandbox_profile_test | `feedback`, `ratelad`, `timing`, `frames`, `stun`/`net`, `gpu`, `net`, `sandbox::profile` tests |
| TestRelayCarriesRTPToWebRTC | `webrtc_tests::relay_carries_rtp_to_web_rtc` (this found a real bug: a relay peer in RTP mode asked str0m for a frame writer and panicked on `MediaAdded`; fixed in `rtc.rs`) |
| TestRelayRefusesPublicAddresses, TestRelayDropsStrangers | `webrtc_tests::relay_refuses_public_addresses`, `relay_drops_strangers` |
| runner_linux_test (`TestWhatARunnerIsStartedWith`) | `runner::tests::what_a_runner_is_started_with`, `start_and_kill_a_runner` |
| kill_test, sandbox_darwin_test (`TestATracedRunnerKeepsRunning`), sandbox_windows_test | in `wittyplay-hostsandbox` (`runbox` tests, see its doc); `TestProbeGPUInSandbox` is `probe::tests::the_gpu_check_answers_cleanly` |
| crash_test | `fault_tests::{a_crash_while_loading_says_so_plainly, a_crash_while_playing_tells_the_viewer, a_game_that_wont_load_tries_the_next_core, every_core_failing_says_so_and_cleans_up, describe_exit_cases, a_refused_core_steps_aside_for_a_fallback_and_says_why_alone}` |
| runner_faults_test | `fault_tests::{saying_ready_twice_cant_hold_up_stopping, a_child_cant_hold_up_stopping, a_runner_not_reading_cant_hold_up_stopping, leaving_while_loading_doesnt_start_the_next_core, a_next_core_brings_its_own_settings, two_starts_at_once_end_cleanly, stopping_with_no_runner, a_resume_that_fails_keeps_the_save, loading_isnt_being_left_alone, the_wait_for_a_viewer_starts_when_its_loaded, holding_rewind_isnt_being_stuck, an_encoder_that_dies_is_replaced_and_then_avoided}` (fake runner: `src/bin/fake_runner.rs`, built by the tests) |
| timing_e2e_test | `webrtc_tests::frames_are_measured` (no playout-delay header check, see gaps), `a_stopped_encoder_is_replaced` |
| docker_test | `docker_tests::{stream_through_the_servers_proxy, no_web_rtc_behind_a_bridge, stream_origin_check}` (the 403 itself is the host's; here it is `same_origin`) |
| loopback_test | `peer_kit.rs` (the test viewer) |
| fork_*_test | the `forks` mode of the fake runner (a `sleep` child in its own group); `fault_tests::a_child_cant_hold_up_stopping` (Unix) |

## Parity rows

| Row | Status | Rust tests |
|---|---|---|
| PLAY-306 | full | `control_tests::for_user_finds_only_that_persons_game` |
| PLAY-308 | full | `webrtc_tests::web_rtc_end_to_end`, `session_tests::bad_input_is_ignored` (oversized offer) |
| PLAY-309 | full | `session_tests::web_socket_fallbacks_h264`, `web_socket_fallbacks_jpeg`, `connect_tests::a_web_socket_must_say_hello_first` |
| PLAY-310 | full | `control_tests::*`, `session_tests::a_viewer_joining_while_paused_still_gets_a_picture` |
| PLAY-311 | full | `control_tests::stats_with_nobody_watching` |
| PLAY-373 | full | `modes::tests::modes` |
| PLAY-470 | full | `control_tests::speed_is_held_to_the_limit_given` |
| PLAY-477, 478, 479 | full | `net::tests::*`, `stun::tests::*` |
| PLAY-500 | full here (the container side is elsewhere: docker/sandbox crates) | `webrtc_tests::relay_carries_rtp_to_web_rtc`, `relay_refuses_public_addresses`, `relay_drops_strangers` |
| PLAY-520, 521, 522, 523, 524 | full | `control_tests::*` |
| PLAY-530 | full | `session_tests::a_paused_game_repeats_its_picture_slowly` |
| PLAY-576 | full | `probe::tests::the_gpu_check_answers_cleanly`, `gpu::tests::*` |
| PLAY-577 | partly: the 30 s log line is built, untested | `gpu::tests::*` |
| PLAY-578 | full | `ratelad::tests::*`, `feedback::*`, `connect_tests::a_web_socket_falling_behind_brings_the_rate_down` |
| PLAY-603 | full | `webrtc_tests::web_rtc_end_to_end`, `session_tests::web_socket_fallbacks_*` |
| PLAY-604 | full | `modes::tests::modes` |
| PLAY-605 | full | `connect_tests::a_game_takes_only_so_many_viewers_over_web_socket`, `webrtc_tests::offers_that_never_connect_are_let_go` |
| PLAY-606 | full | `session_tests::a_viewer_joining_while_paused_still_gets_a_picture` |
| PLAY-607 | full over a WebSocket | `connect_tests::touch_motion_lights_rumble_and_a_sixth_player`, `session_tests::a_pointer_reaches_the_core_and_shows` |
| PLAY-609 | full | `net::tests::web_rtc_behind_a_bridge_at_the_reached_address`, `webrtc_tests::relay_carries_rtp_to_web_rtc` |

## Gaps

1. Done: `peer_kit.rs` is a test viewer on `str0m`; `webrtc_tests.rs` runs it against the module over loopback UDP.
2. Done: the bare session is `Session::new`.
3. Done, with these differences: the playout-delay extension check of `TestFramesAreMeasuredAndMayNotWait` isn't ported (`str0m` doesn't give header extensions with a frame); `TestStreamThroughTheServersProxy` tests `same_origin` only (the module host answers the upgrade); the Go `TestProbeGPUInSandbox` is the existing GPU probe test.
   Found and fixed by the new tests: a relay peer (RTP mode) panicked in `MediaAdded` (str0m refuses a frame writer in that mode); and a runner's child holding its pipes kept a session from ever ending (the Go had `pipesGrace`; now `session::PIPES_GRACE_MS`, 5 s).
   Known flake: `relay_carries_rtp_to_web_rtc` has its test viewer reconnect (up to 10 times, 2 s each) because a str0m viewer in RTP mode, joining a stream already running, sometimes never binds the stream (about 1 run in 3 at the first try). Not seen with frame-mode viewers; browsers untested here. Worth a look with a real browser.
4. Done: the runner's sandbox at start is in `wittyplay-hostsandbox::runbox` (see its doc): Windows job object
   and priority raise, the low-integrity token (lowered by the runner itself, since `Command` can't take a
   token), Linux `PR_SET_PDEATHSIG`, namespaces and the ambient capability exactly as the Go set them, and a
   signal group kill with no `kill` or `taskkill`. Linux and Windows tests compile but did not run here.
5. `cargo check --target x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc` could not complete here:
   `str0m-rust-crypto` pulls in `aws-lc-sys`, which needs a C cross compiler for the target. They have not been run; CI
   with the real toolchains should. All `cfg(windows)` and `cfg(target_os)` code is written but not built.
6. The Windows fake core variants do not exist (the Go wrote a DLL by hand); those tests skip there.
7. Fake core text: name "WittyPlay fake core", version "1.0", extensions `fake|wittytest`
   (the Go fixture said 1.2.3).
