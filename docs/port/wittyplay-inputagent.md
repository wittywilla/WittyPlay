# Port notes: wittyplay-inputagent

Crate `crates/wittyplay-inputagent` (branch `rust-0.10-archive`). Ports the Go package `sandbox/docker/inputagent`
and the command `cmd/wittyplay-input-agent` (the binary is `wittyplay-input-agent`, built from `src/main.rs`).
The Go files are deleted from the branch.

## Shape

- Host side: `Forwarder` is plain blocking code (a caller sends input from wherever it is; a send may wait 2 s to
  connect and 100 ms to write, so async callers use a blocking thread). `Host` (the bridge's host end) is async.
- Container side: `serve` / `serve_with` and `bridge` are async on tokio; the `Sink` they call is sync (the real one
  waits on `xdotool`), so the binary runs a runtime with two workers.
- The bridge is Unix sockets only (`cfg(unix)`): the sandboxes it serves run on Linux.
- Like the Go, `main` clears `WITTYPLAY_INPUT_TOKEN` from its own environment once it has read it (`clear_token`: one
  `unsafe { std::env::remove_var }`, before the runtime starts any thread, with a SAFETY comment, test `tests::the_token_is_cleared_from_the_environment` in `main.rs`; the binary's crate
  root is the only place in this crate that allows unsafe code). `XDoTool` also still removes it from the environment
  of the programs it starts.
- `setBitrate` signals the encoder through `rustix::process::kill_process` (safe), not a `kill` program.

## Go name to Rust name

| Go | Rust |
|---|---|
| `MaxFrame` | `MAX_FRAME` |
| `Forwarder{Addr, Secret, Dial}`, `Send`, `Close` | `Forwarder::new(addr, secret)`, `with_dial`, `send`, `close` |
| `Sink` (`Key`, `Pointer`) | `Sink` (`key`, `pointer`) |
| `MaxPlayers`, `Buttons` | `MAX_PLAYERS`, `BUTTONS` |
| `KeyMap`, `DefaultKeys()` | `KeyMap`, `default_keys()` (`DefaultKeys` is a type alias for the map) |
| `ParseKeys`, `keyName` | `parse_keys`, `key_name_ok` |
| `ControlMark, ControlSize, BitrateMessage` | `CONTROL_MARK, CONTROL_SIZE, bitrate_message` |
| `Agent{Sink, Keys, Bitrate}`, `Handle`, `Release` | `Agent` (`new`, `boxed`, `with_keys`, `with_bitrate`, `handle`, `release`) |
| `Serve`, `ServeWith` | `serve`, `serve_with` (a `CancellationToken` replaces the context) |
| `XDoTool{Width, Height}` | `XDoTool::new(width, height)` |
| `KindVideo, KindAudio, maxPacket` | `KIND_VIDEO, KIND_AUDIO, MAX_PACKET` |
| `Host{Secret, OnPacket}`, `Listen`, `Send`, `Close` | `Host::new(secret, on_packet)`, `listen`, `send` (async), `close` (async) |
| `Bridge(ctx, path, secret, video, audio, agent)` | `bridge(&stop, path, secret, video_port, audio_port, agent)` |
| `main` (env: `WITTYPLAY_INPUT_PORT`, `_INPUT_TOKEN`, `_IO`, `_WIDTH`, `_HEIGHT`, `_KEYS`, `_RTP_VIDEO`, `_RTP_AUDIO`) | `src/main.rs`, same variables, same defaults (1280x720), same exit codes |
| `setBitrate` | `main::set_bitrate` (writes `$XDG_RUNTIME_DIR/kbps`, signals the pid in `encoder.pid`) |

## Go test to Rust test

| Go test | Rust test |
|---|---|
| `TestAgentSendsOnlyChanges` | `agent::tests::the_agent_sends_only_changes` |
| `TestServeNeedsTheSecret` | `serve::tests::serve_needs_the_secret` |
| `TestPlayersNeverShareAKey` | `keys::tests::players_never_share_a_key` |
| `TestParseKeys` | `keys::tests::parse_keys_lays_over_the_defaults`, `agent::tests::the_agent_uses_the_map_its_given` |
| `TestBitrateMessage` | `agent::tests::the_bitrate_message` |
| `TestBridge` | `bridge::unix::tests::the_bridge_carries_rtp_up_and_input_down` |

New tests: `serve::tests::serve_wants_a_long_secret`, `serve::tests::the_forwarder_drops_what_cant_be_sent`,
`bridge::unix::tests::the_host_wants_a_long_secret`, `agent::tests::pointers_and_touches_move_the_pointer`.
Eleven tests in all. They use only loopback sockets and a Unix socket in a temporary folder, never port 9797.

## Parity rows

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-503 run the input agent beside a standalone emulator | full | `serve_needs_the_secret`, `the_bridge_carries_rtp_up_and_input_down`, `the_bitrate_message`, `the_agent_sends_only_changes` |
| PLAY-670 command `wittyplay-input-agent` | partly: the command and its environment are ported; its environment reading and signal handling are not unit-tested (the library under it is) | `serve_needs_the_secret` |

## Gaps and deliberate differences

- The bridge (`Host`, `bridge`) does not exist on Windows. The local sandbox it serves is a Linux one.
- `Forwarder::with_dial` takes a function giving a `TcpStream`; Go's `Dial` could return any connection.
- The binary itself is not run by a test (it needs an X display and `xdotool`); `XDoTool` is not tested for the same
  reason, as in Go.
- Key and button iteration order is sorted (Go's map order was random); only the order of calls to the sink within one
  message differs.
