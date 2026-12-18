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

## Library and metadata

Routes: per-person game notes, recent games, brand logos, console photos, picture choices, game details and their sources, library refresh, and the review, import and versions routes of a games library. Shared modules written for them: `egress` (the one place a source reaches the network, over `ureq`), `gameitem` (a game as the server holds it), `brand`, `details` (the game tables), `sources` (the metadata sources, their keys and meters) and `worker`.

### Decisions

- Details that Go kept in item columns are `wittyplay.*` fields of the server's item (`overview`, `genres`, `studio`, `rating`, `contentRating`, `tagline`, `provider`, `providerId`, `titles`), written with `update_item`; title and year are the item's own. The console is the field `wittyplay.console`.
- Pictures are given to the server with `put_item_image`; the game's own pictures (screenshots) are kept in the module's data folder.
- The worker is one thread parked on a condition variable. It sleeps until the earliest of: a game's next try, a picture's next try, the prune time, or the end of a source's pause. Nothing polls; an idle module does no work.
- A source's key is read with `get_secret` on use and never logged; a key that changes sends done games back to be asked again.
- The scan is the server's: WittyPlay claims a file by its extension (`identify`) and queues the game when the server describes it (`describe`).

### Go to Rust

| Go | Rust |
|---|---|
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
- Not ported, so the Go files stay: the convert and sidecar routes (`wittyplay_convert.go`, `wittyplay_edit.go`; they write in the owner's folders and need the play group's sidecar code), and `decide.go` (the consoles group owns it). `GET /games/{id}/check` is not ported.
- A module can't open a path, so the worker reads no checksums, disc serials or headers, and a game is looked up by its title, the tags in its name, a serial in its name and what the scan kept. Identify claims by extension. The entries inside an archive are not listed by `GET /games/{id}/versions`, and a chosen entry is not checked against the archive.
- `GET /games/scanning` is always empty and `GET .../games/import` always says `scanning: false`: the server scans, and a module sees nothing of a scan's progress.
- Which fields a person typed (so a source never overwrites them) is known only for a game's first `describe`; API 7 has no later source for it.
- `refreshConsoleNames` is left to the consoles group. NFO files and box art beside a game are not read.
- Sets, versions and discs found in a batch scan (`game_items`) don't fit per-file identify.
