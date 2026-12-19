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

## Consoles and cores (group `consoles`)

Files: `src/{engine,platforms,standalone,consoles,decide,bios,custom}.rs`, `src/api/{consoles,cores,gaming_settings,performance}.rs`, `data/{corebuilds,biosknown}.txt`. Migration 2 (`custom_cores`, `custom_core_versions`, `custom_consoles`, `game_core_choice`, `game_core_plays`) is in `schema.rs` with Go's SQL.

## Settings and pages (group `pages`)

Files: `api/{profiles,controls,options,background,bezels,cheats,patches,achievements,home,setup}.rs`
(39 routes), `sources/{mod,online,consoles,store}.rs` (the 19 `Module::source` registrations of
`screens.json`), `log.rs`, `personal.rs`, `common.rs`. Shared modules added: `common.rs`
(`read_json` and number helpers), `personal.rs` (game meta), `log.rs` (the module's log topics, kept for its manifest test;
records do not name a topic yet).
- `api::PENDING` is empty: all 182 operations are routed.

## Library and metadata

Routes: per-person game notes, recent games, brand logos, console photos, picture choices, game details and their sources, library refresh, and the review, import and versions routes of a games library. Shared modules written for them: `net` (the one HTTP client, over `ureq`), `gameitem` (a game as the server holds it), `brand`, `details` (the game tables), `sources` (the metadata sources, their keys and meters) and `worker`.

### Decisions

- Details that Go kept in item columns are `wittyplay.*` fields of the server's item (`overview`, `genres`, `studio`, `rating`, `contentRating`, `tagline`, `provider`, `providerId`, `titles`), written with `update_item`; title and year are the item's own. The console is the field `wittyplay.console`.
- Pictures are given to the server with `put_item_image`; the game's own pictures (screenshots) are kept in the module's data folder.
- The worker is one thread parked on a condition variable. It sleeps until the earliest of: a game's next try, a picture's next try, the prune time, or the end of a source's pause. Nothing polls; an idle module does no work.
- A source's key is read with `get_secret` on use and never logged; a key that changes sends done games back to be asked again.
- The scan is the server's: WittyPlay claims a file by its extension (`identify`) and queues the game when the server describes it (`describe`).

### Go to Rust

| Go | Rust |
|---|---|
| `engine`, `App.eng`, `Cores`, `SystemDir` | `engine::Engine`, `App::engine`, `Engine::cores`, `App::system_dir` |
| `GPUStatus`, `GPUMissing`, `Runner`, `ownRunner` | `App::gpu_status`, `gpu_missing`, `runner`, `own_runner` |
| `gpuMissingFrom`, `plainGPUReason`, `gpuMessage`, `explainMissing`, `renderNodeReason` | `platforms::{gpu_missing_from, plain_gpu_reason, gpu_message, explain_missing, render_node_reason}` |
| `drawsOn`, `drawsHere`, `coreSupportFor`, `coreBuildFor`, `noBuildRefusal`, `alternativeCore`, `installableCore`, `consoleRunsOn` | `platforms::{draws_on, draws_here, core_support_for, core_build_for, no_build_refusal, alternative_core, installable_core, console_runs_on}` |
| `cpuDrawing`, `cardFaults`, `softwareArgs`, `vulkanCard`, `allOfferedNeedCard` | `platforms::{cpu_drawing, card_fault, software_args, vulkan_card, all_offered_need_card}` |
| `ConsoleViews`, `ConsoleView`, `hideCustom`, `consoleTraitsTable`, `shelfLooks`, `consoleRewinds`, `coreNotes`, `shownConsole` | `consoles::{console_views, ConsoleView, hide_custom, console_traits_table, shelf_look_for, console_rewinds, core_note_for, shown_console}` |
| `handleGameConsoles`, `handleGameModes`, `handleGameEmulators` | `api::consoles::{do_consoles, do_modes, do_emulators}` |
| `ConsoleOffers`, `rpc.Offer`, `ReadyEmulator`, `StandaloneWords` | `standalone::{Offers, Offer, ready_emulator, standalone_words}` (seam: `OfferSource`) |
| `PreferredCores`, `PreferredCore`, `PickCore`, `gameCoreChoice`, `NoteCorePlay` | `decide::{preferred_cores, preferred_core, pick_core, game_core_choice, note_core_play}` |
| `handleGaming`, `handleCoreInstall*`, `handleCoreRemove`, `handleUnpackedClear`, console/game core handlers | `api::cores::{do_gaming, do_install, do_install_progress, do_remove, do_unpacked_clear, do_console_core_*, do_game_core_*}` |
| `coreChoices`, `markBestCore`, `coreBIOS`, `coreFitsConsole` | `api::cores::{core_choices, best_core, core_bios, core_fits_console}` |
| `biosFinder`, `findBIOS`, `installBIOS`, `sweepBIOS`, `regionBIOSFor`, `biosFilesFor`, `defaultBIOS`, `biosRuleMet` | `bios::{BiosFinder, App::find_bios, install_bios, sweep_bios, region_bios_for, bios_files_for, default_bios, bios_rule_met}` |
| `gamingSettings` handlers | `api::gaming_settings::{do_get, do_put}` (settings.json via `get_settings`/`put_settings`) |
| `profiles`, `gamingSetting`, `resolutionFor`, `recommendProfile` | `api::performance::{profiles, gaming_setting, resolution_for, recommend_profile, do_profiles_get, do_profile_put}` |
| `customCoresOn`, `customAllowed`, `customLocked`, `auditCore` | `custom::{custom_cores_on, custom_allowed, custom_locked, audit_core}` |

### Go test to Rust test

| Go | Rust |
|---|---|
| `TestTheCoreBuildTableIsRead`, `TestHowACoreDraws`, `TestANoBuildRefusalSaysWhatToUse`, `TestEveryOfferedCoreIsInTheBuildTable` | `platforms::tests::{the_core_build_table_is_read, how_a_core_draws, a_no_build_refusal_says_what_to_use, every_offered_core_is_in_the_build_table}` |
| `TestGPUMissingSaysWhy`, `TestGPUMessageSaysNotHereAndWhy`, `TestEveryCardFaultHasAProcessorPath`, `TestHowACoreDrawsOnAMacWithACard`, `TestDolphinWithNoCardOnlyOnLinux`, `TestVulkanCardIsWhatTheCheckFound`, `TestRenderNodeReason` | `platforms::tests::{gpu_missing_says_why, gpu_message_says_not_here_and_why, every_card_fault_has_a_processor_path, how_a_core_draws_on_a_mac_with_a_card, dolphin_with_no_card_only_on_linux, vulkan_card_is_what_the_check_found, render_node_reason_says_what_to_add}` |
| `TestEveryConsoleRowIsComplete`, `TestRewindIsOnByDefaultForTheOlderConsoles`, `TestEveryConsoleTheModuleKnowsHasARow`, `TestEveryConsoleHasACaseAndACartridge`, `TestEveryCoreHasANote` | `consoles::tests::*` |
| `TestTheConsolesList`, `TestStandaloneWords` (modes, emulators) | `api::consoles::tests::{the_consoles_list, modes_and_emulators}` |
| `TestCoreBIOSNeed`, `TestCoreChoicesForAConsole`, `TestAGamesOwnCore`, `TestTheGamingView` | `api::cores::tests::{core_bios_need, core_choices_for_a_console, a_games_own_core, the_gaming_view}` |
| `TestGamingSettingsAreWittyPlays` | `api::gaming_settings::tests::gaming_settings_are_wittyplays` |
| `TestPerformanceProfiles`, `TestResolutionFor`, `TestRecommendProfile` | `api::performance::tests::{performance_profiles, resolution_for_each_setting, recommend_a_profile}` (the `gameLimits`/`StartOptions` asserts belong to options.go and are not ported here) |
| `TestTheBIOSTableIsRead`, `TestBIOSFoundByChecksum`, `TestBIOSFoldersBesideAGame`, `TestAGameStartsOnABIOSOfItsRegion`, `TestTheSweepAfterAScan` | `bios::tests::*` (the sweep test checks the one-at-a-time rule; its folders come from a seam, see gaps) |
| `TestTheCardCheckRunsInTheBackground`, `TestACoreWithNoBuildHereIsRefusedWithAnAlternative`, `TestAGameWithNoCoreSaysWhereItPlays` | not ported: the first needs a runner that can be stubbed per call (the seam `Options::probe_gpu` exists), the others need install over HTTP or `CheckGame` (play group) |
| `TestCustomCoresNeedTheMachinesSay` | `api::custom::tests::custom_cores_need_the_machines_say` (the password asks are the host's, see gaps) |
| `TestCustomRoutesRefuse` | `api::custom::tests::custom_routes_refuse` (no "without the password" asserts; an upload is raw bytes, not a form) |
| `TestAnApprovedCoreIsCheckedEveryTime` | `api::custom::tests::an_approved_core_is_checked_every_time` |
| `TestCustomConsoles` | `api::custom::tests::custom_consoles` (a library "set to" a console is a library holding games for it, see gaps) |
| (new) | `api::custom::tests::{licence_claims, consoles_from_file_types}`, `fetch::tests::*` (private addresses, redirects) |

### PLAY rows

| PLAY | Status | Rust test(s) |
|---|---|---|
| PLAY-371, 373, 374 | full | `api::consoles::tests::*` |
| PLAY-375 | partly: `encoders` is always empty (no API 7 call for encoders) | `api::cores::tests::the_gaming_view` |
| PLAY-376, 377, PLAY-466 to 479 | full (profile-filled keys see the settings default as "not set", see gaps) | `api::gaming_settings::tests::*` |
| PLAY-379, 380, 515 to 519 | full | `api::performance::tests::*` |
| PLAY-381 to 388 | full, except the download itself: partly, needs an HTTP `Fetch` (gap) | `api::cores::tests::*` |
| PLAY-140 to 185 | full (notes, support, licences) | `consoles::tests::every_core_has_a_note`, `platforms::tests::*` |
| PLAY-549 | partly: finding works; library folders come from a seam (gap) | `bios::tests::*` |
| PLAY-580 | elsewhere: `UnpackedCache` seam, the play group's archives set it | `api::cores::tests::core_choices_for_a_console` |
| PLAY-389 to 403, 481, 572, 573 | full for the routes and their checks; staging an upload takes the whole file in memory (see gaps); the test-load itself needs a runner, so it is checked at the seam (`wittyplay-cores` and `-stream` tests cover staging and the probe) | `api::custom::tests::*`, `fetch::tests::*` |

### Gaps

- Custom cores and custom consoles (15 routes) are ported in `api/custom.rs` and `custom.rs`. `Manager::custom` is set, so approved cores are listed while custom cores are on; it uses what the host said last about native code (`custom_cores_on_cached`), which `.start` and every custom route refresh. The play group calls `custom::check_custom_core` before a core starts and `custom::custom_for` to lift a console's "not playable yet".
- The upload routes take the file as the call's body (octet-stream, `?name=`, `?replaces=`, `?sha256=`, per `docs/port/manifest.md`), so the body is held in memory up to `x-witty-max-body` (about 1.5 GB) before it is staged. `api.json` lists only `name`; `replaces` and `sha256` are read from the query too, and the settings group's page may add them to `api.json`.
- The HTTP client is `ureq` 3 (rustls, ring) in `net.rs`, one `Net` shared by every user (`net::shared()`): it answers `wittyplay_meta::Http` (sources, logos, pictures), `wittyplay_cores::Fetch` (cores) and `wittyplay_emulators::install::Fetcher` (emulator installs). It connects only to public addresses (checked on what the name resolves to, unless the host's proxy is set, which then decides), follows redirects by hand (web addresses only, the caller asked before each) and keeps addresses out of its errors.
- `x-witty-confirm` (Go `who.Confirmed`, the `password-refused` audit) is enforced by the host; the module does not see it.
- No `Hello.Machine`: "custom cores allowed on the machine" is the capability `native.run`; `WMS_GAMING_NO_CUSTOM_CORES=1` still locks them off. The test console is shown only with `WMS_GAMING_TESTCORE=1`.
- Custom cores stay in the module's own `custom-cores` folder and the runner loads them from there, after the whole file is read and its SHA-256 compared before every start; they are not handed to `verify_native` (which only places files `native.json` lists).
- A library "set to" a custom console (blocking its removal) is not in the API 7 library list; a library holding games for the console counts instead.
- No API 7 call for encoders (`GET /gaming` `encoders`, hardware encoders in `Configure`) or a games library's folders (BIOS sweep): the sweep takes a `BiosFinder::set_roots` seam; with none it finds nothing. A game's absolute path is also not given, so `find_bios_near` needs the play group to pass one.
- `settings.json` keys have defaults, and the host returns them as if set, so Go's "set by hand wins over a profile" treats a value equal to the default as not set.
- `gamingCores`, `gamingProfile`, `gamingCustomCores`, `consoleNamesKept` are not settings.json keys: they stay in `wittyplay_config`.
- Console counts: no `Counts` call; they are counted from `list_items`. The library a console opens is the one with most of its games (the kept choice of `consoleHomes` is not read).
- `rpc/manual.go`, `rpc/gen.go`, `rpc/doctor.go`: Go's process RPC plumbing has no Rust equivalent (the crates are called directly); API 7 has no doctor hook, so Go's `Doctor` findings and the Docker `Summary` they were made from are not ported.
- `performanceRows` (SDUI) belongs to the settings/pages group.
- `decide.rs` holds only what this group needs from `decide.go`; `PlanGame`, `Configure`, `PlanOnly`, `CoreStartFailed` and `applyGameSettings` are `planner::ConsolePlanner`; `CheckGame` is `check::check_game`.
- Item facets: a game's console is read from item field `wittyplay.console` (or `console`); confirm against the scan.
- Not in the play group, left for the other groups: `rpc/gen.go` has no code that starts, streams or stops a game; `rpc/manual.go`, `rpc/diag_host_test.go` stay.
- Routes live under `/api/v2/modules/wittyplay` (`play::game::ROUTE_BASE`), where Go answered under `/api/v1/modules/...`.
- Item ids are strings in API 7; the play code keeps Go's `i64` and refuses ids that are not numbers.
- Profiles: API 7 does not say a person's kind, so `play::profiles` notes it from each call (a profile not yet seen counts as
  a Kids profile, which only narrows). A server profile with an age ceiling has no equivalent in `Who`.
- Sockets have no Away/SignIn calls, so the hello's `reached` address is removed before it reaches the stream and presence
  is from the calls seen. `notify` is not declared by the module.
- The desktop's own page and assets (`/kasm/{sid}/{ticket}/...` over HTTP) cannot be an `api.json` route: only the
  websocket (`kasmSocket`) is ported, and the page is the web client's.
- The planner: `planner::ConsolePlanner` is the one `play::plan::Planner` (the test console, the other consoles' core, BIOS,
  GPU and custom-core checks, fallbacks, Satellaview and libdragon, a person's settings, and what a failed start writes
  against a core). `Configure` sets the manager's runner, `ffmpeg` (from `list_tools`), session limits, UDP port, public
  addresses and STUN. There is no hardware-encoder list in API 7, so none is set. `gamingSetting` follows the profiles.
- `listGameEmulators` and the console offers: `Docker` is the engine's `standalone::OfferSource` (set when the engine is
  built), so `GET /games/{id}/emulators`, the consoles list and the console cards all include the standalone emulators.
- API 7 has no call for the BIOS folder, so it is `<data>/bios`.
- Emulator installs download through `net::shared()`.
- Shared crate change: `wittyplay_docker::KasmProxy::upstream(session, ticket)` (constant-time ticket check).
- Operations left on `api::PENDING` are the other groups' (see the file).
| `api/profiles.go` handlers | `api::profiles::do_*` (11 routes) |
| `api/controls.go` | `api::controls::do_get`, `do_put` |
| `api/options.go` | `api::options::do_schema`, `do_get`, `do_put`, `do_validate`, `do_core_options` |
| `api/background.go` | `api::background::do_get/put/upload/delete/image`, `forget_user` |
| `api/bezels.go` | `api::bezels::do_list/add/image/delete`, `forget_user` |
| `api/cheats.go` | `api::cheats::do_get/put/import` |
| `api/patches.go` | `api::patches::do_list/add/put/delete`, `patch_rom`, `forget_user` |
| `api/achievements.go` | `api::achievements::do_list`, `do_badge`  |
| `api/home.go` | `api::home::do_home`, `do_check` (`check::check_game`) |
| `api/setup.go` | `api::setup::do_setup` (records `setupDone` in the module's config) |
| `api/sdui_sources.go` | `sources::online` (recent, collections, friends, rooms, room, invites, saveStates, memories, controllers, privacy, kidsFriends), `sources::consoles` |
| `api/sdui_store.go` | `sources::store` (library, storeConsoles, storeEmulators, setup, refresh, consolePhotos, performance) |
| `rpc/sdui.go` | `sources::consoles` |
| `rpc/log.go` | `log.rs` (topics `core`, `runner`, `capture`, `firmware`, `settings`) |
| `ui/ui.go` | `screens.json` and its tests in `sources::tests` |
| `rpc/gen.go` | nothing here: the facade for the old host has no API 7 counterpart. Its `stream.*` and `cores.*` functions (play, install, GPU, BIOS) belong to the play and cores groups. The file is left for them to delete. |
| `handleGameMeta`, `handleRecentGames` | `api::library::meta` |
| `handleBrandLogos`, `handleGameLogoImage` | `api::library::logos`, `brand` |
| `handleConsolePhoto*` | `api::library::photos` |
| `handleGamePictures*`, `callBudget` | `api::library::pictures` (`CallBudget`) |
| `handleGameMetadata`, facets, search, match, sources, status | `api::library::details` |
| `gameWorker`, `gameDetailsTask` | `worker::Worker` |
| `gamesources.go` | `sources` |
| `games_review.go`, `scan_found.go` | `api::library::review` |
| `scan_identify.go`, `scan_describe.go` | `scan_hooks` |
| `schema.go` | `schema` (migrations 1, 2, 3, 4, 6, 8, 9 and the scan's 5) |

### Tests

| Go | Rust |
|---|---|
| `TestControlsAndProfiles` | `api::pages_tests::controls_and_profiles`, `layouts_have_limits` |
| background tests (none in Go) | `a_background_is_checked_and_remade`, `forget_takes_the_picture_away` |
| `TestImagesAreDecodedAndRemade` | `images_are_decoded_and_remade` |
| `TestCheatsAreEachPersonsOwn`, `TestCheatFilesAreReadNotKept` | `cheats_are_each_persons_own`, `cheat_files_are_read_not_kept` |
| `TestPatchesAreForGrownUpsAndTheirOwn`, `TestPatchesHaveLimits` | `patches_are_for_grown_ups_and_their_own`, `patches_have_limits` |
| `TestGameSettingsFollowTheirLevels`, `TestOnlyAnAdminSetsWhatEveryoneStartsWith` | `game_settings_follow_their_levels`, `only_an_admin_sets_what_everyone_starts_with`, `what_the_server_allows_comes_from_its_settings` |
| `TestASettingsFileGoesThroughTheAPI`, `TestSettingsSchemaAndCoreOptions` | `a_settings_file_goes_through_the_api`, `settings_schema_and_core_options` |
| `TestGamesHome`, homespeed | `games_home`, `games_home_asks_the_host_a_few_times` |
| `TestGameCheck`, `TestItemAchievements` | `game_check_asks_the_cores_group`, `achievements_say_why_there_are_none` |
| setup | `setup_is_for_administrators` |
| `TestPlayOnlineSources`, `TestMemoriesList...`, `TestPlayOnlineWithAGame`, `TestPrivacyAndKidsFriendsSources`, `TestSDUIItemsPagesAndDispatches` | `sources::tests::{online_sources_give_nothing_..., friends_rooms_the_room_and_controllers, invites_come_with_accept_and_decline, memories_list_only_games_the_profile_may_see, a_game_played_is_in_the_recent_row, a_host_can_invite_a_friend_and_take_it_back, privacy_and_kids_friends, answers_are_paged_and_held_to_the_sources_limit}` |
| `TestStoreCommandsAreWittyPlaysRoutes`, `TestStoreSourcesAreForAdministrators`, `TestStoreConsoleRows`, `TestLibrarySource`, `TestFilteredQuery` | `screens_declare_every_source_and_command_that_is_answered`, `the_store_is_for_administrators`, `the_consoles_rows_say_where_each_stands`, `one_consoles_rows_hold_its_cores_and_bios`, `emulator_rows_offer_what_can_be_done`, `the_library_source_lists_games_and_consoles`, `the_filter_bar_narrows_and_sorts`, `a_scan_going_on_shows_before_the_host_keeps_the_games` |
| `TestTVPages`, ui tests | `the_recent_row_is_drawn_by_device`, `screens_declare_every_source_and_command_that_is_answered` |
| `rpc/sdui_test` `TestConsoleItems` | `sources::tests::the_consoles_come_ready_first` |
| (new) | `log::tests::topics_are_the_manifests` |

PLAY rows covered: 285-302, 343-347, 351-361, 404-406, 453-454, 509, 512, 533, 537, 588-589, 600 (split), 610.

### Direct calls (there are no hooks)

The consoles and cores group's answers are called directly: `consoles::{console_views, era_and_ports, console_standing, shown_console}`, `api::cores::{gaming_consoles, core_choices}`, `api::performance::{profile, profiles, recommend_profile, gaming_setting, resolution_for}`, `play::docker::Docker::catalog`, `Cores::install_progress`, `Manager::probe_options`. The library group's: `sidecar::{apply, controls}`, `api::library::details::{library_refresh_state, game_refresh_words, refresh_words}`, `api::library::photos::photos_on`, `meta_sources::wikidata_on`, `api::achievements`.
- The play group has no hooks: the pages call it directly. Friends are `api::online::{play_friends, play_presence, presence_of, kids_friends, people}`; rooms are `play::seats::SeatBook::{tables_now, view}` (a room's code and device come from `view`); invites are `play::invites::InviteBook::{from, to}`; saves and screenshots are read from `app.save_dir(user, item)` by `api::saves::list_saves_in` and `api::shots::list_shots`; the running game is `app.play.manager.for_user(user)` (`api::play::session_for`), which `api/options.rs` and `api/cheats.rs` apply settings, auto-save and cheats to, and whose core options (`wait_options`, `core_options`) the settings pages read.
- `lifecycle::forget` (on `user.deleted`) clears the `schema::PER_USER` tables, calls `background::forget_user`, `bezels::forget_user`, `patches::forget_user` and removes the emulator settings and saves.

### Gaps

- Scan progress: a module sees no scan, so "Finding your games" cards and "Finding games: n so far" console tiles are gone.
- Achievements: games in archives are answered `unsupported` (the checksum would need the archive unpacked, which only the server can do); the checksum of any other file is taken from the bytes the host's `read_item_file` streams (at most `RA_MAX_SIZE`), and kept in `cache/gamemeta/retroachievements/hashes/<item>.json` with the path and size it was taken at (the host gives no modification time).
- `POST /setup/games` no longer tells the old host; `setupDone` is kept in the module's config and read by the setup source.
- The upload-slot 503 carries no `Retry-After`.
- The host `User` has no profile kind, so the kind of each profile is what `play::profiles` has seen of it (a profile that has not opened WittyPlay yet has none: the friends rules treat it as a Kids profile, and the Kids friends page lists only profiles seen as Kids).
- Home and source items come from the typed host `Item`. Overview, tagline, titles and backdrop are read from `fields["wittyplay.*"]`, and the console from `fields["wittyplay.console"]`; the names need agreeing with the library group. The host has no genre/sort facets in `listItems`, so home reads the library once and cuts the shelves itself (cap 5000 games).
- The hero shuffle is day-seeded but cannot match Go's random order.
- "The library kept for a console" no longer exists; a console opens the library with most of its games.
- `testing_games` is read from the environment only.
| TestPlayCountsAndRecentGames, TestGameMetaIsEachPersonsOwn | `api::library::meta::tests::*` |
| TestLogoServiceAsksNobodyWithoutConsent | `api::library::logos::tests::brand_logos_need_consent`, `brand::tests::logo_names` |
| TestConsolePhotosAndBrandLogos, TestConsolePhotoVersions | `api::library::photos::tests::*` |
| TestGamePicturesAPI, TestPicturesCheckAsksTheServerABoundedNumberOfTimes | `api::library::pictures::tests::*` |
| TestGameSourcesAndMatches, TestNewKeysRequeue | `worker_tests::{matches_are_chosen_locked_and_cleared, sources_keys_and_tests}` |
| TestDescribeAndWorker, TestFailingSourceBacksOff | `worker_tests::{finds_details_and_sets_the_item, failing_sources_back_off}` |
| TestRefreshLibraryDetails | `worker_tests::library_refresh_counts` |
| TestGameFacets | `worker_tests::order_and_facets` |
| (games review) | `api::library::review::tests::*` |
| TestIdentifyClaims | `scan_hooks::tests::claims_by_name` |

PLAY rows: 348-350, 372, 407-409, 410 (files of their own only), 411-414, 415-440, 455-456, 284.

### Gaps

- The Go files of this group are deleted (with their tests, including the achievements and sidecar tests that lived in gamepictures_test.go: those two features belong to the play group and need a Rust test there).
- The convert and sidecar routes and `GET /games/{id}/check` are ported (see the check, convert and sidecar section below).
- A module can't open a path, so the worker reads no checksums, disc serials or headers, and a game is looked up by its title, the tags in its name, a serial in its name and what the scan kept. Identify claims by extension. The entries inside an archive are not listed by `GET /games/{id}/versions`, and a chosen entry is not checked against the archive.
- `GET /games/scanning` is always empty and `GET .../games/import` always says `scanning: false`: the server scans, and a module sees nothing of a scan's progress.
- Which fields a person typed (so a source never overwrites them) is known only for a game's first `describe`; API 7 has no later source for it.
- `refreshConsoleNames` is left to the consoles group. NFO files and box art beside a game are not read.
- Sets, versions and discs found in a batch scan (`game_items`) don't fit per-file identify.

## Check, convert and sidecar (`check.rs`, `sidecar.rs`, `api/convert.rs`, `api/sidecar.rs`)

### Go to Rust

| Go | Rust |
|---|---|
| `App.CheckGame` (`api/decide.go`) | `check::check_game(app, host, game) -> Value`, the answer shape of Go; `api::home::do_check` is pointed at it |
| `wittyplay_sidecar.go`: the scan's reading of a game's `.wittyplay` | `sidecar::apply(app, host, game, console) -> Applied` (title, year, fields, `local`), to be called from the scan's `describe` |
| `sidecarControls` | `sidecar::controls(app, game_id, console) -> Option<ControlSet>` |
| `findSidecar`, `readSidecar`, `writeSidecarFile`, `libraryDoc`, `identityFor`, `gameFacts` | `sidecar::{find_sidecar, read_sidecar, write_sidecar_file, library_doc, identity_for, game_facts}` |
| `wittyplay_edit.go` (`GET\|PUT /games/{id}/wittyplay`, `/picture`, `/download`, `/import`, `/writeout`) | `api::sidecar::{do_get, do_put, do_picture, do_download, do_import, do_writeout}` |
| `wittyplay_convert.go` (`GET\|POST\|DELETE /games/wittyplay/convert`, `/status`, `GET /convert/counts`, `POST /convert`) | `api::convert::{do_counts, do_start, do_stop, do_status, do_setup_counts, do_setup_start}`; progress lives in `App::convert` (`Converter`) |
| `gatherGame`, `writeOutGame`, `convertGames` | `convert::{gather_game, write_out_game, convert_games}` |

### Go test to Rust test

| Go | Rust |
|---|---|
| `TestTheProcessorDrawsWhereACoreCan` (check) | `check::tests::the_processor_draws_where_a_core_can` |
| `TestAGPUGameSaysNotOnThisServerEverywhere` (check) | `check::tests::a_gpu_game_says_not_on_this_server` |
| `TestPlayRefusals` (check) | `check::tests::the_check_says_what_is_missing` |
| `TestAMacCardPlaysPS2OnPlay` (check) | `check::tests::a_mac_card_plays_ps2_on_play` |
| `TestScanReadsAGamesWittyplay` | `sidecar::tests::scan_reads_a_games_wittyplay`, `a_wittyplay_is_found_by_either_name` |
| `TestConvertAPI` | `api::convert::tests::the_convert_api`, `one_conversion_at_a_time_and_a_stop` |
| `TestSidecarEditorAPI` | `api::sidecar::tests::the_sidecar_editor_api`, `the_editor_is_for_administrators_and_known_games` |
| `TestSetupConvertRoutes` | `api::convert::tests::the_setup_convert_routes` |

The Go `decide.go` keeps `PlanGame`, `PickCore` and the rest (other groups); only `CheckGame` and its helpers left it, and the check parts of its tests.

### Gaps

- Where the games are: the routes treat a game's first file (`Game::path()`, the `path` of `wittyplay_game_details`) as a path this process can open, as the play group does. The module API 7 file model gives a module only item-relative files, and `files.write` folder settings refuse a library's folder, so on a strictly sandboxed module writing beside a game fails with the Go message "the game's folder can't be written to" and counts as a failed game; reading works wherever the path opens.
- A module cannot create a server task in API 7: jobs are started by the host (`POST /v1/jobs/{id}` with a `run` id, then `job_progress`). `POST /convert` therefore answers 202 with the task key Go gave (`wittyplay/wittyplay-convert-<nanos>`) and the conversion's progress is read from `GET /games/wittyplay/convert/status`; no `job_progress` is sent, since there is no run id to send it to.
- `sortTitle` from a `.wittyplay` is not carried to the server: API 7 items have no such field.
- The scan hook (`sidecar::apply`) and `sidecar::controls` are called by `scan_hooks::describe` and `api::controls`.

## The last Go of the module program (`api/`, `rpc/`, `cmd/wittyplay-module`)

Deleted: `api/{api,config,corefixes,decide}.go` and their tests, `rpc/{doctor,gen,manual}.go` and their tests,
`cmd/wittyplay-module/main.go`, `go.mod`, `go.sum`, and the API 6 manifests (`module.json`, `integration.json`,
`facade.json`, `sdui.json`). `rpc/gen.go` and the handler table of `rpc/manual.go` were the API 6 facade (the server
calling methods of this process by name); API 7 has the routes, sockets, events and hooks of `main.rs` instead.

| Go | Rust |
|---|---|
| `api.Get`, `Routes`, `with`, `writeJSON`, `visibleGame` | `app::App`, `api::router`, `web::*`, `gameitem` (see the table at the top) |
| `App.Configure` (the runner, FFmpeg, `hwEncoders`, limits, network settings) | `planner::configure`, and `encoders::{probe, switched_on}` for the hardware encoders (below) |
| `hwEncoder`, `hardwareEncoders`, `switchedOnEncoders`, `softwareEncoders` | `encoders::{Found, probe, switched_on, software_encoders}` |
| `PlanGame`, `PlanOnly`, `planOn`, `StartRefusal`, `GPURefusal`, `CoreStartFailed` | `planner::{ConsolePlanner::plan, plan_only, plan_on, start_refusal, gpu_refusal}` |
| `PickCore`, `PreferredCore(s)`, `NoteCorePlay`, `WatchCorePlay` | `decide::{pick_core, preferred_core, preferred_cores, note_core_play}`, `api::games` (the watch) |
| `rpc.Doctor` (`Finding`) | `play::docker::status::{Docker::doctor, findings, check_result}`, answered as the manifest's `host` check in `main.rs` |
| `onTheInternet` (`rpc/manual.go`) | `wittyplay_core::internet::on_the_internet`, used by the module's fetches (`net.rs`) and by custom cores (`wittyplay-cores`) |
| `rpc.Busy`, `Stop`, `Start` | `Module::busy` (games, containers and the details worker), the end of `main`, `Docker::startup` |

| Go test | Rust test |
|---|---|
| `TestFetchedAddressesAreOnTheInternet` | `wittyplay_core::internet::tests::fetched_addresses_are_on_the_internet` |
| `TestOldGameCubeNamesBecomeGC`, `TestOldGamepadMapsGo` | `schema::tests::{old_gamecube_names_become_gc, old_gamepad_maps_go}` |
| `TestTheProcessorDrawsWhereACoreCan`, `TestAGPUGameSaysNotOnThisServerEverywhere`, `TestPlayRefusals` (the plan parts) | `planner::tests::{the_processor_draws_where_a_core_can, a_gpu_game_is_turned_away_before_a_runner_starts, play_refusals}` |
| `TestSoftwareCoreStandsInForAGPUCore`, `TestTheOtherCoresAreFallbacks`, `TestAMacCardPlaysPS2OnPlay` (the pick), `TestAMacPlays3DSOnAzaharsProcessor`, `TestHowPlayWentIsCounted` | `planner::tests::{a_software_core_stands_in_for_a_gpu_core, the_other_cores_are_fallbacks, a_mac_card_plays_ps2_on_play, a_mac_plays_3ds_on_azahars_processor, how_play_went_is_counted}` |
| `TestHardwareEncodersAreOnUntilTurnedOff` | `encoders::tests::hardware_encoders_are_on_until_turned_off` |
| `TestDiagnosticsOnThisMachinesDesktop` | `play::docker::tests::diagnostics_on_this_machines_desktop` (the desktop is this machine's own, not a stand-in) |
| `TestAnEmulatorsStreamUsesTheGraphicsCardFirst` | `play::docker::host::tests::encoders_are_chosen` |
| `TestControlsAndProfiles`, `TestForget` | `api::pages_tests::controls_and_profiles`, `lifecycle` (`user.deleted`) |

What the port found missing and added: the hardware encoders were never handed to the stream (`Config::hw_encoders`,
`gpu_encoders` and `have_encoder` stayed empty), and the address check for fetched cores let NAT64, 6to4, Teredo,
documentation, benchmark and reserved addresses through. The planner also read the host system from the process, not
the engine, so a plan and its pick could disagree under test.

### Gaps

- The server's own encoder probe is not in API 7 (`list_tools` gives a program's name, version and path), so the
  module tries each hardware encoder once, with a tiny FFmpeg encode, the first time a game starts with a given FFmpeg
  (`encoders::probe`, kept for the run). `h264_vaapi` is tried only where `/dev/dri/renderD128` exists.
- `doctor.Check` gave a list of findings; a manifest check gives one verdict, a detail and a fix, so the findings are
  folded into those (worst first).

## The tools

`cmd/wittyplay-check`, `cmd/wittyplay-emuschema` and `cmd/wittyplay-probe` are ported to the crates of the same names, each with its own notes: [wittyplay-check.md](wittyplay-check.md), [wittyplay-emuschema.md](wittyplay-emuschema.md), [wittyplay-probe.md](wittyplay-probe.md). None was dropped.
