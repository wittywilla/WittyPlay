# The module crate: wittyplay

The module program: `api/`, `rpc/` and `ui/` of the Go module, as route groups of the crate `crates/wittyplay`.
How a group is ported is in [RULES.md](RULES.md) ("Porting a group of routes").

## Decisions

- Routes answer Go's JSON and Go's error words; errors are problems that also carry Go's `error` field.
- Admin settings come from the server (`settings.json`), read once and forgotten on `settings.changed`.
- Migrations keep the Go version numbers (1–9), so a Go database opens as it is.
- `api::PENDING` lists the `api.json` operations not ported yet; it is empty when the port is done.

## Go to Rust

| Go | Rust |
|---|---|
| `api.App`, `api.Get` | `app::App`, `App::new` (the database opens on first use) |
| `App.Config`, `App.SetConfig` | `App::config`, `App::set_config` |
| `App.configText` (for admin settings) | `App::settings.text` |
| `writeJSON`, `writeErr`, `readJSON`, `pathInt`, `who` | `web::reply`, `web::Fail`, `web::body`, `web::path_int`, `web::Who::of` |
| `adminRoute` | `Who::admin_only` |
| `coreFixesOn`, `handleCoreFixes` | `api::gaming::core_fixes_on`, `do_core_fixes` |

## Tests

| Go | Rust |
|---|---|
| (new) | `api::tests::every_operation_has_a_route`, `concrete_fills_parameters` |
| config round trip | `app::tests::config_round_trip`, `no_folder_is_unavailable` |
| configText | `settings::tests::values_read_as_go_did`, `read_once_until_changed` |
| core fixes route | `api::gaming::tests::core_fixes_for_administrators` |

## Play group (play, rooms, seats, invites, online, saves, standalone emulators)

Routes: `api/{play,seats,online,invites,saves,docker,emulators}.rs` (`do_*` functions); sockets `openPlayStreamSocket`
and `kasmSocket` (`api::SOCKETS`); events `session.stopped` and `user.deleted` (`lifecycle.rs`). Shared code in
`src/play/` (`game`, `plan`, `prepare`, `live`, `seats`, `invites`, `peers`, `players`, `profiles`, `reach`, `clock`,
`docker/{host,schema,launch,catalog,status}`). Deleted from the Go tree: `api/{play,seats,sessions,rooms,invites,peers,
online,saves,lifecycle,emulators,docker_routes}.go` and their tests, `rpc/docker*.go` and their tests.

| Go | Rust |
|---|---|
| `playGame`, `prepareGame` | `api::games::do_play_game`, `do_prepare_game` |
| `playGameEmulator` | `api::emulators::do_play_game_emulator` |
| `play_socket` | the `openPlayStreamSocket` socket, `api::play` |
| `kasm` handler | the `kasmSocket` socket (`api::emulators::kasm_socket`), tickets by `KasmProxy::upstream` |
| `rpc.DockerBackend` | `play::docker::Docker` (`launch`, `offers`, `console_offers`, `catalog`, `install`, `status`, `diagnostics`) |
| `rpc.DockerSession`, `LaunchOptions`, `Refusal` | `play::docker::launch::{Session, LaunchOptions, Refusal}` |
| `seatBook`, `inviteBook`, `liveGames` | `play::seats::SeatBook`, `play::invites::InviteBook`, `play::live::LiveGames` |
| `playFriends`, `playPresence`, `mayJoinRoom` | `api::online::{play_friends, play_presence, may_join_room}` |

Go test to Rust test:

| Go | Rust |
|---|---|
| `TestDockerRoutesAreAdminOnly` | `play::docker::tests::routes_are_admin_only` |
| `TestDockerDisabledByDefault`, `...UnavailableIsGraceful`, `...SettingsAreChecked`, `...StartupSweep` | `disabled_by_default`, `unavailable_is_graceful`, `settings_are_checked`, `startup_sweep` |
| `TestDockerSessionLaunch`, `...RefusesSmallMachines`, `...UnverifiedInstallIsNotRun`, `...LocalSandbox` | `session_launch`, `refuses_small_machines`, `unverified_install_is_not_run`, `local_sandbox` |
| `TestDockerCatalogAndInstalled`, `...InstallJob`, `TestEmulatorSettings`, `TestBiosStatus` | `catalog_and_installed`, `install_job`, `emulator_settings`, `bios_status` |
| `TestEmulatorsNameConsolesTheLibraryHas`, `TestManualEmulatorRoutes`, `TestOwnPrograms` | `emulators_name_consoles_the_library_has`, `manual_emulator_routes`, `own_programs` |
| `TestPlayWithAnEmulator` | `play_with_an_emulator` |
| `TestDockerAndKasmRoutes` | `api::emulators::tests::{emulator_ids, desktop_names, answers_are_under_the_routes}` and `session_launch` (the ticket) |
| `TestManifestListsDockerSettings`, host-file tests | `play::docker::schema::tests`, `play::docker::host::tests` |
| `TestPlayFriendsFollowTheRules`, `TestPresenceSharesOnlyWhatAProfileAllows`, `TestPlayOnlineRoutes` | `api::online::tests::{friends_follow_the_rules, presence_shares_only_what_a_profile_allows, online_routes}` |
| `TestInviteBook`, `TestInvitesToAFriend` | `play::invites::tests::invite_book`, `api::invites::tests::invites_to_a_friend` |
| `TestPlay*`, prepare, seats, saves, peers tests | `api::games::tests::{prepare, playing_a_game}`, `play::seats::tests`, `api::saves::tests`, `play::peers::tests` |

Parity rows covered: PLAY-187 to 197, 305, 314 to 374 (the play, seats, rooms, invites, online, saves and docker
routes), 374 (`listGameEmulators`, see the gaps), 482 to 500, 574, 575, 582, 585, 586.

## Gaps

- Not in the play group, left for the other groups: `wittyplay_sidecar.go` is the scan's hook and goes with the library
  scan; `rpc/gen.go` has no code that starts, streams or stops a game; `rpc/manual.go`, `rpc/diag_host_test.go` stay.
- Routes live under `/api/modules/wittyplay` (`play::game::ROUTE_BASE`), where Go answered under `/api/v1/modules/...`.
- Item ids are strings in API 7; the play code keeps Go's `i64` and refuses ids that are not numbers.
- Profiles: API 7 does not say a person's kind, so `play::profiles` notes it from each call (a profile not yet seen counts as
  a Kids profile, which only narrows). A server profile with an age ceiling has no equivalent in `Who`.
- Sockets have no Away/SignIn calls, so the hello's `reached` address is removed before it reaches the stream and presence
  is from the calls seen. `notify` is not declared by the module.
- The desktop's own page and assets (`/kasm/{sid}/{ticket}/...` over HTTP) cannot be an `api.json` route: only the
  websocket (`kasmSocket`) is ported, and the page is the web client's.
- The planner seam: `PlanGame`, `PickCore`, `applyGameSettings` and `CoreStartFailed` belong to the consoles/cores and
  settings groups; they implement `play::plan::Planner` and call `Play::set_planner`. Until then a game plans with the
  built-in test core only. `gamingSetting` ignores performance profiles for the same reason, and the hardware-test wait
  before a game is skipped.
- `listGameEmulators` and the console offers: the consoles group calls `app.play.docker(app)?.offers(...)` and
  `console_offers(...)`.
- API 7 has no call for the BIOS folder, so it is `<data>/bios`.
- Installs use `NoFetch` (the crate has no HTTP client): an install fails in words until the egress fetcher is given
  with `Docker::set_fetcher`.
- Shared crate change: `wittyplay_docker::KasmProxy::upstream(session, ticket)` (constant-time ticket check).
- Operations left on `api::PENDING` are the other groups' (see the file).
