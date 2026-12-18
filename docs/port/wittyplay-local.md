# wittyplay-local

Ports Go `sandbox/local/` (local.go, limits.go, proc_unix.go, proc_windows.go). The Go package `docker/images/base/embed.go` is deleted: this crate embeds `docker/images/base/entrypoint.sh` with `include_bytes!`, so the Docker images and the local sandbox run the same file.

## Public API

`Local::new(dir)` is a `wittyplay_docker::Runtime`. Fields `dir`, `agent` (the input agent program), `look` (an optional `LookFn` that finds programs, for tests) and `goos`. `Local::missing()` says in words what this machine lacks (bubblewrap, Xvfb, FFmpeg, ...); `args(&Spec, entrypoint, agent, unit)` and `args_limits_only(...)` (FreeBSD: limits only) build the command line. A spec for it is made with `Request{local: true, ..}`. The session code calls `Lifecycle::start(&spec)` over `Arc<Local>`.

## Names

| Go | Rust |
|---|---|
| `local.Local` | `Local` (`Runtime`) |
| `Local.Missing`, `args`, `argsLimitsOnly` | `missing`, `args`, `args_limits_only` |
| `Entrypoint` (embed) | `ENTRYPOINT` (`include_bytes!("../../../docker/images/base/entrypoint.sh")`) |
| `/run/wittyplay` tool dir | `TOOL_DIR` |
| `limits.go` | `limits.rs` |
| `proc_unix.go`, `proc_windows.go` | `proc.rs` (process groups by `rustix::process::kill_process_group`, no unsafe; Windows ends the process by a `Notify`) |

## Tests

| Go test | Rust test |
|---|---|
| `TestArgsBoxTheEmulatorIn` | `tests::args_box_the_emulator_in` |
| `TestArgsRefuseWhatIsntLocalOrIsWeakened` | `tests::args_refuse_what_isnt_local_or_is_weakened` |
| `TestMissingSaysWhy` | `tests::missing_says_why` |
| `TestArgsLimitsOnly` | `tests::args_limits_only_turns_paths_into_this_machines` |
| (new) | `tests::the_entrypoint_is_the_images`, `tests::a_sandbox_starts_pauses_stops_and_goes` (Unix, with a stand-in `systemd-run` script) |

## Parity rows

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-483 `docker.runtime` (this machine's own sandbox with bubblewrap, Linux; limits only, FreeBSD) | partly: the runtime itself is here; the setting is in `wittyplay-docker` | `tests::args_box_the_emulator_in`, `tests::args_limits_only_turns_paths_into_this_machines` |
| PLAY-497 base image entrypoint | full: the same `entrypoint.sh` | `tests::the_entrypoint_is_the_images` |

## Gaps

- The sandbox command lines are tested; the full start of a real bubblewrap, Xvfb and FFmpeg stack is not run in the tests (no real programs, no sound). `a_sandbox_starts_pauses_stops_and_goes` uses a stand-in script.
- Windows signals only kill (no process groups); the local sandbox is for Linux and FreeBSD in practice.
