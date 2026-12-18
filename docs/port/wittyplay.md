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

## Settings and pages (group `pages`)

Files: `api/{profiles,controls,options,background,bezels,cheats,patches,achievements,home,setup}.rs`
(39 routes), `sources/{mod,online,consoles,store}.rs` (the 19 `Module::source` registrations of
`screens.json`), `log.rs`, `hooks.rs`, `personal.rs`, `common.rs`. Shared modules added: `common.rs`
(upload slots, atomic writes, visible-game helpers), `hooks.rs` (what other groups answer, see below),
`personal.rs` (game meta), `log.rs` (the module's log topics).

### Go to Rust

| Go | Rust |
|---|---|
| `api/profiles.go` handlers | `api::profiles::do_*` (11 routes) |
| `api/controls.go` | `api::controls::do_get`, `do_put` |
| `api/options.go` | `api::options::do_schema`, `do_get`, `do_put`, `do_validate`, `do_core_options` |
| `api/background.go` | `api::background::do_get/put/upload/delete/image`, `forget_user` |
| `api/bezels.go` | `api::bezels::do_list/add/image/delete`, `forget_user` |
| `api/cheats.go` | `api::cheats::do_get/put/import` |
| `api/patches.go` | `api::patches::do_list/add/put/delete`, `patch_rom`, `forget_user` |
| `api/achievements.go` | `api::achievements::do_list`, `do_badge` (data via `LibraryHooks::achievements`) |
| `api/home.go` | `api::home::do_home`, `do_check` (via `CoreHooks::check_game`) |
| `api/setup.go` | `api::setup::do_setup` (records `setupDone` in the module's config) |
| `api/sdui_sources.go` | `sources::online` (recent, collections, friends, rooms, room, invites, saveStates, memories, controllers, privacy, kidsFriends), `sources::consoles` |
| `api/sdui_store.go` | `sources::store` (library, storeConsoles, storeEmulators, setup, refresh, consolePhotos, performance) |
| `rpc/sdui.go` | `sources::consoles` |
| `rpc/log.go` | `log.rs` (topics `core`, `runner`, `capture`, `firmware`, `settings`) |
| `ui/ui.go` | `screens.json` and its tests in `sources::tests` |
| `rpc/gen.go` | nothing here: the facade for the old host has no API 7 counterpart. Its `stream.*` and `cores.*` functions (play, install, GPU, BIOS) belong to the play and cores groups. The file is left for them to delete. |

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

### Hooks other groups implement (`hooks.rs`, defaults know nothing)

- `CoreHooks`: `check_game`, `game_core`, `console_traits` (era, players), `console_names`, `console_standing`, `console_views`, `core_choices`, `install_progress`, `emulator_catalog`, `performance_rows`.
- `LibraryHooks`: `achievements`, `achievement_badge`, `finding_games`, `refresh_state`, `game_refresh_words`, `console_photos_on`, `wikidata_on`.
- `PlayHooks`: `friends`, `presence`, `own_presence`, `kids_friends`, `profile_kinds`, `tables`, `invites_from`, `invites_to`, `saves`, `shots`.
- The lifecycle owner calls `background::forget_user`, `bezels::forget_user`, `patches::forget_user` on `user.deleted`, and adds migration 8 (console rename across the tables) once those tables exist.

### Gaps

- `POST /setup/games` no longer tells the old host; `setupDone` is kept in the module's config and read by the setup source.
- The upload-slot 503 carries no `Retry-After`.
- The host `User` has no profile kind, so Kids friends rows stay empty until `PlayHooks::profile_kinds` is implemented.
- Home and source items come from the typed host `Item`. Overview, tagline, titles and backdrop are read from `fields["wittyplay.*"]`, and the console from `fields["wittyplay.console"]`; the names need agreeing with the library group. The host has no genre/sort facets in `listItems`, so home reads the library once and cuts the shelves itself (cap 5000 games).
- The hero shuffle is day-seeded but cannot match Go's random order.
- "The library kept for a console" no longer exists; a console opens the library with most of its games.
- `testing_games` is read from the environment only.
