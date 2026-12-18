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

## Gaps

- 181 of 182 operations are still on `api::PENDING`.

## Consoles and cores (group `consoles`)

Files: `src/{engine,platforms,standalone,consoles,decide,bios,custom}.rs`, `src/api/{consoles,cores,gaming_settings,performance}.rs`, `data/{corebuilds,biosknown}.txt`. Migration 2 (`custom_cores`, `custom_core_versions`, `custom_consoles`, `game_core_choice`, `game_core_plays`) is in `schema.rs` with Go's SQL.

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
| `custom_test.go`, `customconsoles` routes | not ported (see gaps) |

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
| PLAY-389 to 403, 481, 572, 573 | not done (custom cores, custom consoles, download) | none |

### Gaps

- Custom cores and custom consoles (15 routes, `custom.go`, `rpc` parts) are not ported: `GET /gaming/custom`, `PUT /gaming/custom/enabled`, `POST .../staged/{upload,url,placed}`, `.../staged/{token}/approve`, `DELETE .../staged/{token}`, `PUT/DELETE .../cores/{id}`, `.../cores/{id}/{reapprove,rollback,files}`, `POST/PUT/DELETE .../consoles[/{id}]`. `custom.rs` holds the gates (`custom_cores_on`, `audit_core`); `wittyplay-cores` already has `CustomStore` for the rest. `Manager::custom` is not set yet, so no approved custom core is listed.
- No outbound HTTP client in the SDK or workspace: `Options::fetch` (`wittyplay_cores::Fetch`) has no implementation, so core install and "from an address" fail until one exists.
- `x-witty-confirm` (Go `who.Confirmed`, the `password-refused` audit) is enforced by the host; the module does not see it.
- No `Hello.Machine`: "custom cores allowed on the machine" is the capability `native.run`; `WMS_GAMING_NO_CUSTOM_CORES=1` still locks them off. The test console is shown only with `WMS_GAMING_TESTCORE=1`.
- `verify_native` only places files `native.json` lists, so an administrator-approved custom core cannot be moved into `WITTY_NATIVE`.
- No API 7 call for encoders (`GET /gaming` `encoders`, hardware encoders in `Configure`) or a games library's folders (BIOS sweep): the sweep takes a `BiosFinder::set_roots` seam; with none it finds nothing. A game's absolute path is also not given, so `find_bios_near` needs the play group to pass one.
- `settings.json` keys have defaults, and the host returns them as if set, so Go's "set by hand wins over a profile" treats a value equal to the default as not set.
- `gamingCores`, `gamingProfile`, `gamingCustomCores`, `consoleNamesKept` are not settings.json keys: they stay in `wittyplay_config`.
- Console counts: no `Counts` call; they are counted from `list_items`. The library a console opens is the one with most of its games (the kept choice of `consoleHomes` is not read).
- `rpc/manual.go`, `rpc/gen.go`, `rpc/doctor.go`: Go's process RPC plumbing has no Rust equivalent (the crates are called directly); the doctor findings need the play group's Docker summary.
- `performanceRows` (SDUI) belongs to the settings/pages group.
- `decide.rs` holds only what this group needs from `decide.go`; `PlanGame`, `CheckGame`, `Configure` stay with the owner of `decide.go`.
- Item facets: a game's console is read from item field `wittyplay.console` (or `console`); confirm against the scan.
