# wittyplay-docker

Ports Go `sandbox/docker/` (backend, spec, lifecycle, runtime, kasmproxy, fake) and `sandbox/docker/engine/`. The container Dockerfiles and `entrypoint.sh` under `docker/images/` are unchanged: they are not Go. `docker/images/base/embed.go` is deleted (the `wittyplay-local` crate embeds the same `entrypoint.sh` with `include_bytes!`).

## Public API

- `build(Request) -> Result<Spec, Error>` makes the hardened spec; `check(&Spec)` refuses a weakened one. `Request` carries `local` (the local sandbox), `host` (this machine's own desktop) or an image.
- `Runtime` (async-trait, no context argument: wrap a call in `tokio::time::timeout`): `available`, `pull`, `create`, `start`, `stop`, `remove`, `pause`, `unpause`, `logs`, `inspect`, `list`, `ensure_network`. Implemented by `engine::Engine` (a Docker or Podman daemon), `Fake` (tests), `wittyplay_local::Local` and `wittyplay_hostsandbox::host::Host`.
- `Lifecycle::new(Arc<dyn Runtime>)` with `max`, `idle`, `max_lifetime`, `pull`, `now`; `start(&Spec) -> Container`, `get`, `count`, `touch`, `for_user`, `pause`/`resume`, `stop`, `stop_because`, `stop_all(&Arc)`, `reap`, `run(&Arc, CancellationToken)` (the reaper), `sweep_orphans`. `Container::done()` resolves when it has gone.
- `Settings` (JSON keys `docker.enabled`, ...) with `load`/`save`/`clean`/`limits`/`lifecycle(rt)`, `schema(&emulators)`, `choose(&settings, docker_up, emulator_id, stream) -> Backend`, `default_runtime(goos)`, `runtime_choices(goos)`.
- `KasmProxy`: `register(session, "http://host:port", password, ttl)`, `forget`, `ticket`, `path`, `serve(hyper Request<Incoming>) -> Response<Body>`. The caller strips the `/kasm` prefix.

## Names

| Go | Rust |
|---|---|
| `docker.Runtime` | `Runtime` trait (async; `ctx` dropped) |
| `docker.Spec`, `Mount`, `Publish`, `Info`, `NetworkSpec`, `NetworkInfo`, `Status` | same names; `Info.created` is unix seconds, serialized RFC3339 (`rfc3339::serde_secs`) |
| `docker.Build(Request)`, `Check`, `Pinned`, `LocalImage`, `cleanSlash` | `build`, `check`, `pinned`, `local_image`, `clean_slash` (re-exported as `clean_path`) |
| `docker.Limits`, `Limits.withDefaults`, `GPU` | `Limits`, `Limits::with_defaults`, `GPU` |
| `docker.Backend`, `Settings`, `Field`, `Schema`, `Choose` | `Backend` (plus `Unknown(String)` to keep "backend X is none an emulator can be given"), `Settings`, `Field`, `schema`, `choose` |
| `docker.Lifecycle`, `Container`, `RedactKeys` | `Lifecycle`, `Container`, `redact_keys` |
| `docker.Fake` | `Fake` (setters `set_down`, `fail_next_create`, `fail_next_start`, `set_machine`, `add`, `exit`, `live`, `pulled`, `specs`, `container`) |
| `docker.KasmProxy` (`http.Handler`) | `KasmProxy::serve` (hyper 1) |
| `docker.NewSecret`, `BasicAuthHeader`, `LoopbackURL` | `new_secret`, `basic_auth_header`, `loopback_url` |
| `engine.Engine`, `Connect`, `parseHost` | `engine::Engine`, `connect`, `connect_to(host)`, `engine::host::parse_host` (unix, tcp, http, npipe) |
| engine create body, inspect, log demux | `create_body`, `info_from_inspect`, `demux_logs` |

## Tests

| Go test | Rust test |
|---|---|
| `TestBuildIsHardened` | `tests::build_is_hardened` |
| `TestBuildRefuses` | `tests::build_refuses` |
| `TestCheckRefusesWeakenedSpecs` | `tests::check_refuses_weakened_specs` |
| `TestLifecycleIdleAndLifetime` | `tests::lifecycle_idle_and_lifetime` |
| `TestLifecycleExitedByItself` | `tests::lifecycle_exited_by_itself` |
| `TestLifecycleOrphanSweep` | `tests::lifecycle_orphan_sweep` |
| `TestLifecycleConcurrencyLimit` | `tests::lifecycle_concurrency_limit` |
| `TestLifecycleCleansUpAFailedStart` | `tests::lifecycle_cleans_up_a_failed_start` |
| `TestUnavailableIsReported` | `tests::unavailable_is_reported` |
| `TestKasmProxyEnforcesAuth` | `kasmproxy::tests::kasm_proxy_enforces_auth` |
| `TestServerInAContainersHostPaths` | `tests::server_in_a_containers_host_paths` |
| `TestLifecyclePauseAndResume` | `tests::lifecycle_pause_and_resume` |
| `TestLifecycleOneGameEach` | `tests::lifecycle_one_game_each` |
| `TestLocalSpec` | `tests::local_spec` |
| `TestStreamSettingsReachTheContainer` | `tests::stream_settings_reach_the_container` |
| `TestImagesBuiltHere` | `tests::images_built_here` |
| `TestHostPaths` | `tests::host_paths_are_refused_or_taken` |
| `TestSettingsRuntime` | `tests::settings_runtime` |
| lifecycle_redact test | `tests::redact_keys_hides_only_the_key` |
| spec_appimage tests | `tests::app_run_only_for_app_images`, `program_folder_is_read_only`, `check_refuses_exec_tmpfs` |
| engine `integration_test.go` | `engine::tests::engine_integration_hardened_container` (`#[ignore]`: needs a Docker daemon and a registry) |
| (new) | `tests::host_spec`, `settings_round_trip_and_schema`, `rfc3339::tests::times_round_trip`, `kasmproxy::tests::location_rewriting_and_privacy`, `engine::host::tests::docker_host_is_read`, engine mock-daemon tests over a Unix socket (`available_says_what_it_found`, `create_sends_the_hardened_body_and_refuses_weak_specs`, `errors_carry_the_daemons_words`, `networks_and_lists_are_read`), `the_create_body_carries_every_field`, `pulls_split_the_digest_from_the_name`, `logs_are_demultiplexed_and_capped`, `inspect_is_read_into_info` |

## Parity rows

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-335 pause route | partly: the lifecycle pause/resume; the route is elsewhere: the `wittyplay` module crate (`rpc/`) | `tests::lifecycle_pause_and_resume` |
| PLAY-336 resume route | partly: as above; route elsewhere: the module crate | `tests::lifecycle_pause_and_resume` |
| PLAY-337 stop route | partly: `Lifecycle::stop`; route elsewhere: the module crate | `tests::lifecycle_one_game_each` |
| PLAY-342 `/kasm` route | partly: `KasmProxy::serve` with auth, ticket, sandboxed page; the mounting route is elsewhere: the module crate | `kasmproxy::tests::kasm_proxy_enforces_auth` |
| PLAY-482 `docker.enabled` | full (setting); the "off by default" check on the route is elsewhere: the module crate | `tests::settings_round_trip_and_schema` |
| PLAY-483 `docker.runtime` | full (`runtime_choices`, `default_runtime`, `choose`); the runtimes themselves are `wittyplay-local` and `wittyplay-hostsandbox` | `tests::settings_runtime` |
| PLAY-484 `docker.network` | full | `tests::server_in_a_containers_host_paths` |
| PLAY-485 `docker.internal` | full | `tests::stream_settings_reach_the_container` |
| PLAY-486 `docker.publishLoopback` | full (setting and `Publish.host_ip`); the validation test is in the module crate | `tests::settings_round_trip_and_schema` |
| PLAY-487 `docker.maxContainers` | full | `tests::lifecycle_concurrency_limit` |
| PLAY-488 `docker.memoryMB` | full (value and clamp); "refuses small machines" check is elsewhere: the module crate | `tests::build_is_hardened` |
| PLAY-489 `docker.cpus` | full | `tests::build_is_hardened` |
| PLAY-490 `docker.pids` | full | `tests::check_refuses_weakened_specs` |
| PLAY-491 `docker.idleMinutes` | full | `tests::lifecycle_idle_and_lifetime` |
| PLAY-492 `docker.maxHours` | full | `tests::lifecycle_idle_and_lifetime` |
| PLAY-493 `docker.gpu` | full | `tests::build_is_hardened` |
| PLAY-494 `docker.backend` | full (`Backend`, `choose`); the Kasm proxy is `KasmProxy` | `kasmproxy::tests::kasm_proxy_enforces_auth` |
| PLAY-495 `docker.images` | full | `tests::images_built_here` |
| PLAY-496 `docker.hostPaths` | full | `tests::host_paths_are_refused_or_taken` |
| PLAY-497 base image | full: Dockerfile and `entrypoint.sh` unchanged (the entrypoint is also embedded by `wittyplay-local`) | `tests::build_is_hardened` |
| PLAY-498 Flycast image | full: Dockerfile unchanged | `tests::images_built_here` |
| PLAY-503 input agent beside an emulator | elsewhere: `wittyplay-inputagent` | `wittyplay-inputagent` tests |
| PLAY-575 orphan sweep and reaper | full | `tests::lifecycle_orphan_sweep`, `tests::lifecycle_idle_and_lifetime` |
| PLAY-670 command `wittyplay-input-agent` | elsewhere: `wittyplay-inputagent` | `wittyplay-inputagent` tests |

## Gaps

- The Docker client talks to `unix://`, `tcp://`/`http://` and `npipe://`. TLS (`tcp` with `DOCKER_TLS_VERIFY` and certificates) and `ssh://` hosts are refused with a clear error. The Go engine used the Docker SDK, which supports them.
- `KasmProxy` forwards to an `http://` upstream only. A KasmVNC container is reached on a private address over plain http as in the default setup; an `https://` upstream is refused.
- The Docker integration test is `#[ignore]` (it needs a daemon and a registry). The mock-daemon tests cover the request bodies and the parsing instead.
- `Lifecycle::start` is meant to be run to completion by the caller; it is not cancel-safe half way (the Go had a context for it).
