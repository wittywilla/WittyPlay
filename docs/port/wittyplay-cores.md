# wittyplay-cores

Port of Go `cores/` (`binfmt.go`, `coreinfo.go`, `cores.go`, `custom.go`): the libretro cores on this machine. It finds
them, installs the ones this server offers, reads their `.info` files, and keeps the custom cores an administrator brings.

A core is someone else's native code, and in module API 7 the only folder that may run code is `WITTY_NATIVE`. So a
download is now two steps: the module puts the one library file in its own data folder, and the host moves it into
`WITTY_NATIVE` (`POST /v1/native/verify {file}` answers `{path}`). That call, and the network, are behind small traits so
this crate has no HTTP client and tests need no network.

## Go names to Rust names

| Go | Rust |
|---|---|
| `cores.Core`, `cores.Manager` | `Core`, `Manager{dir, data, system, extra, custom, fetch, native, builds}` (`manager.rs`) |
| `Manager.List`, `Find`, `ForConsole`, `AllForConsole`, `Playable` | the same names, snake case |
| `Manager.Install(ctx, id)`, `InstallProgress`, `Remove` | `install(id, &AtomicBool)` (the flag is the cancel; Go's `ctx`), `install_progress`, `remove` |
| `CanDownload`, `Offered`, `DownloadURL`, `DefaultExtra` | `can_download`, `offered`, `download_url`, `default_extra` |
| `extractOne`, `isLocal`, assets install | `extract_one`, `is_local`, `Manager::install_assets` |
| `ParseBinary`, `ReadBinary`, `Binary` | `parse_binary`, `read_binary`, `Binary` (`binfmt.rs`) |
| `ParseInfo`, `Info`, `Firmware`, `CleanText`, `CleanExtensions`, `CleanProbe` | `parse_info`, `Info`, `Firmware`, `clean_text`, `clean_extensions`, `clean_probe` (`coreinfo.rs`) |
| `custom.go`: `CustomStore`, `Staged`, `Limits`, `StageReader`, `StageURL`, `ListPlaced`, `StagePlaced`, `Commit`, `AddExtras`, `Verify`, `RemoveVersion`, `RemoveCore`, `SuggestID`, `AvoidTableID`, `CheckFetchURL`, `CheckFileName` | `CustomStore`, `Staged`, `Limits`, `stage_reader`, `stage_url`, `list_placed`, `stage_placed`, `commit`, `add_extras`, `verify`, `remove_version`, `remove_core`, `suggest_id`, `avoid_table_id`, `check_fetch_url`, `check_file_name` (`custom.rs`) |
| `http.Client` field | `Fetch` trait (`FetchRequest`, `Fetched`, `FetchError`); the module plugs its own client in |
| the move into the run folder | `NativeVerify` trait (`verify(file) -> path`), implemented by the module over `POST /v1/native/verify` |
| `native.json` (new) | `Builds` (`builds.rs`), embedded with `include_str!` and parsed by `Builds::embedded()` |

## What is new, and why

- **A build must be listed.** `Manager::install` refuses a core that `native.json` has no entry for on this OS and CPU
  (name, `os`, `arch`, `kind: core`). When an entry has `sha256` or `size`, the extracted library file is held to them; when
  it has neither (they are pinned at release), nothing more is checked. A pin that doesn't match throws the download away.
- **Install order:** fetch (one host, three redirects at most, https only), extract the one file, check it against the pin,
  write it into the data folder, `native.verify`, assets, then the record `id.core.json` goes in the data folder.
- **`Manager.dir` is the folder verify moves into** (`WITTY_NATIVE`); the record file lives in `Manager.data`, which falls
  back to `dir`.
- **The idle limit** of a download is the `Fetch` implementor's job (`FETCH_IDLE`, 60 s, goes in `FetchRequest.idle`).
- `Fetch::get` is told the redirect policy as a function (`RedirectCheck`), so the same client serves core downloads (three
  hops, `https://buildbot.libretro.com` only) and custom URLs (five or more hops refused, every hop re-checked by
  `check_fetch_url`).
- Everything else is as Go had it: the licences, the non-commercial refusal, the custom-core approvals, every limit and
  every error word. `check_fetch_url` uses the `url` crate, which turns odd IPv4 spellings into the address they mean, so
  those are refused as the address they are.
- Unicode format characters (category Cf) are removed from text a core reports, by a hand-written range list in `util.rs`
  (no new dependency).

## Public API the module calls

```rust
use wittyplay_cores::{Manager, CustomStore, Fetch, NativeVerify};
let mut m = Manager::new(native_dir);          // WITTY_NATIVE
m.data = data_dir; m.system = system_dir; m.fetch = Some(Arc::new(client)); m.native = Some(Arc::new(host_verify));
let core = m.install("fceumm", &cancel)?;      // None when the core is not offered here
```

## Go tests to Rust tests

All 45 tests are in the crate (`cargo test -p wittyplay-cores`). Fixtures are in memory (`testutil.rs`); the working core is
the `wittyplay-fakecore` library.

| Go | Rust |
|---|---|
| `TestNoNonCommercialCoreOffered` | `manager::tests::no_non_commercial_core_offered` |
| `TestDownloadURLIsFixedHost` | `manager::tests::download_url_is_fixed_host` |
| `TestExtractOneTakesOnlyTheNamedFile` | `manager::tests::extract_one_takes_only_the_named_file` |
| `TestRedirectAwayIsRefused` | `manager::tests::redirect_away_is_refused` |
| `TestListAndForConsole` | `manager::tests::list_and_for_console` |
| `TestAssetsRefuseToEscape` | `manager::tests::assets_refuse_to_escape` |
| `TestAssetsInstall` | `manager::tests::assets_install` |
| `TestInstallProgress` | `manager::tests::install_progress` |
| `TestPlayableSkipsACoreMissingItsBIOS` | `manager::tests::playable_skips_a_core_missing_its_bios` |
| `TestParseBinary` | `binfmt::tests::parse_binary_reads_what_a_file_says_it_is`, `parse_binary_says_plainly_what_isnt_a_library`, `describe_and_refusal_use_the_words_people_know` |
| `TestStageRefusesHostileUploads` | `custom::tests::stage_refuses_hostile_uploads`, `stage_refuses_a_huge_file`, `stage_refuses_another_computers_core` |
| `TestPackages` | `custom::tests::packages_a_full_package`, `packages_refuse_anything_odd`, `packages_a_zip_bomb_stops_at_the_limit`, `packages_too_many_files`, `packages_a_bios_file_already_there_is_never_overwritten`, `extras_add_info_and_files_to_an_approved_version` |
| `TestVersionsAndTampering` | `custom::tests::versions_and_tampering`, `a_version_can_be_removed_alone` |
| `TestTheSameFileAgainKeepsWhatCameWithIt` | `custom::tests::the_same_file_again_keeps_what_came_with_it` |
| `TestPlacedFiles` | `custom::tests::placed_files` |
| `TestSuggestID` | `custom::tests::suggest_id_names_a_core_from_its_file` |
| `TestParseInfoIsUntrusted` | `coreinfo::tests::parse_info_is_untrusted` (plus `clean_probe_cleans_what_a_core_says_of_itself`, `invalid_bytes_are_dropped_not_replaced`) |
| `TestCheckFetchURL` | `custom::tests::check_fetch_url_refuses_what_is_not_public`, `check_file_name_refuses_what_means_a_path` |
| `TestStageURL` | `custom::tests::stage_url_fetches_what_is_public`, `stage_url_reports_a_download_that_stops_arriving` |

Added (no Go test): `manager::tests::{a_build_that_is_not_listed_is_refused, a_download_that_does_not_match_its_pin_is_thrown_away,
a_host_that_refuses_a_core_keeps_nothing, a_cancelled_download_stops, a_server_that_says_no_is_reported,
install_refuses_what_it_should_not_download, is_local_keeps_paths_inside}`, `builds::tests::*` (2),
`custom::tests::{clear_staging_removes_what_was_waiting, hash_and_scan_sees_a_word_across_a_read_boundary,
stage_url_with_no_client_does_not_fetch}`.

## Parity rows (`docs/plans/parity/wittyplay.md`)

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-140 to PLAY-185 (each core's offer, licence, note, install source) | partly: the catalogue is `wittyplay-core`; this crate holds the install rules and `list`/`for_console` | `manager::tests::list_and_for_console`, `download_url_is_fixed_host` |
| PLAY-186 (non-commercial cores never offered) | full | `manager::tests::no_non_commercial_core_offered` |
| PLAY-231, PLAY-232 (app actions) | elsewhere: the module's routes call `Manager::install` / `remove` | none here |
| PLAY-381 (follow an install) | full | `manager::tests::install_progress` |
| PLAY-382 (install a core) | partly: install, refusals, pin and cancel are here; the route and the "no build here, try another" answer are the module's | `manager::tests::install_refuses_what_it_should_not_download`, `a_build_that_is_not_listed_is_refused` |
| PLAY-383 (remove a core) | partly: `Manager::remove` here, route elsewhere | none (no Go test either) |
| PLAY-391, PLAY-392, PLAY-393 (stage by upload, URL, placed file) | full for the staging rules; routes elsewhere | `custom::tests::stage_refuses_hostile_uploads`, `stage_url_fetches_what_is_public`, `placed_files` |
| PLAY-396, PLAY-397 (edit, delete a custom core) | partly: `remove_core` here; the record edit is the module's | `custom::tests::versions_and_tampering` |
| PLAY-398, PLAY-399 (reapprove, roll back) | full for the file rules | `custom::tests::versions_and_tampering` |
| PLAY-400 (add info or a package) | full | `custom::tests::packages_a_full_package`, `extras_add_info_and_files_to_an_approved_version` |
| PLAY-572 (background install, progress, 5 minute limit) | partly: progress, cancel and `DOWNLOAD_TIMEOUT` here; the background task and 5 minute timer are the module's | `manager::tests::assets_install`, `a_cancelled_download_stops` |
| PLAY-573 (fixed server, no redirect away) | full | `manager::tests::redirect_away_is_refused`, `download_url_is_fixed_host` |

## Gaps

- A custom core that is approved must still go through `native.verify` before it runs. The crate keeps the approved file in
  the custom folder (`core_path`); moving it to `WITTY_NATIVE` is the module's step (it holds the host client).
- Directory entries' DOS attributes in a zip are not checked on their own: the `zip` crate shows only the Unix mode.
- No real HTTP client is here, on purpose. The module's `Fetch` must enforce `FetchRequest.idle` and `timeout`.
