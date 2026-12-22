# wittyplay-scan

Port of Go `gamescan/` (names, detect, scan, sets, store). Uses `wittyplay-gameid`, `wittyplay-archive`,
`wittyplay-core` and `wittyplay-store`. A synchronous library; archives are only read through the archive crate's
worker process.

## Hooks (module API 7)

The module crate calls this library; the server never does.

| Go entry point | Rust | Called from |
|---|---|---|
| `Begin(db, id, lib)` | `Scan::new(Option<Arc<Db>>, ScanLibrary)` | `scan_hooks`, at a scan's first folder |
| `Scan.Add(ctx, files, total)` | `Scan::folder(&dyn Source, folder, &[ScanFile]) -> Vec<Option<Claim>>` | `scan_hooks::identify_batch` |
| `Scan.Finish(ctx, offline)` | `Scan::finish(complete)` | `library.scan.finished` |
| `Detection`, `ListedItem`, `Entry` (`api/scan_describe.go`, `scan_identify.go`, `scan_glue.go`) | `store::{detection, listed_item, entry}` | `describe` |
| `ListedGame`, `VersionsOf`, `NoteItem`, `ItemAt`, `Serial`, `SetSerial` | `store::{listed_game, versions_of, match_item, note_item, item_at, serial, set_serial}` | `describe` and the module's own rescans |
| `Decide`, `DecideReviewed`, `PinEntry` | `store::{decide, decide_reviewed, pin_entry}` | the module's review routes |
| `ReviewList`, `ReviewCounts`, `GameReview*`, `GameSuggestion` | `store::{review_list, review_counts, GameReview, GameReviewItem, GameSuggestion}` | the module's review routes |
| `ForgetLibrary`, `RegionsChanged`, `RereadAll` | `store::{forget_library, regions_changed, reread_all}` | library removal, owner's region order, full rescan |
| the migration at version 5 | `store::{SCHEMA, MIGRATION_VERSION, register()}`; call `register()` before `Db::open` | boot |

A file is read through a `Source` (the server's `readScanFile`, a folder in tests), a piece of at most 1 MiB at a time,
only when it is new or has changed, and only while the source has time left. A file there was no time for goes by its name
and folder, and is read at the next scan. Paths are the library's own, with `/` between folders.

## Go names to Rust names

| Go | Rust |
|---|---|
| `CleanName`, `SearchTitle`, `NameKey`, `Words`, `ParseGameName`, `TitleCase`, `SortTitle`, `gameBaseName` | `names::{clean_name, search_title, name_key, words, parse_game_name, title_case, sort_title, game_base_name}` |
| `GameVerdict`, `GameJudgeVersion`, `How*`, `Review*` | `detect::{GameVerdict, GAME_JUDGE_VERSION, HOW_BYTES/EXT/FOLDER/CHOSEN, REVIEW_NEEDS/BLOCKED/DUPLICATE/IGNORED}` (JSON keys unchanged, so saved verdicts read back) |
| the consoles table (`freshConsoles`, `consoles`) | `detect::{fresh_consoles, consoles, ConsoleTable}` |
| `folderHint`, `hintNames`, `normalName`, `judgeFile`, `decide`, `decideByFolder`, `consoleName` | `detect::{folder_hint, judge_file, decide, console_name}` (rest private) |
| `archiveIndex` and its `judge`, `judgeArchive`, `judgeAmbiguous`, `judgeSet`, `proofForSet`, `mainEntry` | `index::ArchiveIndex` (crate-private) and the same-named methods in `detect.rs` |
| `archiveIndex.add`, `games`, `verdictFor`, `saveVerdicts`, `save`, `noteFile`, `saveNotes`, `dumpGame` | `ArchiveIndex::{add, game_files + merge_games, verdict_for, save_verdicts, save, note_file, save_notes}`, `index::dump_game` |
| `mergeGames`, `linkVersions`, `versionRank`, `revisionOf`, `mainFileOf`, `crcOfFile`, `payloadCRC` | `sets::{merge_games, link_versions, ...}` |
| `Problem`/`problemText`, `DecryptedCopyPlays` | `problem_text`, `DECRYPTED_COPY_PLAYS` |

## Go tests to Rust tests

All in `src/tests/`. Tests that read archives need the archive worker built beside the test program and skip with a
note without it. Tests are synthetic (the fixtures of `wittyplay-gameid` with a `fixture` dev-dependency).

| Go | Rust |
|---|---|
| `TestDiscoverGamesOneConsole`, `...Auto`, `...MultiFile`, `...Zip` | `games::discover_games_one_console`, `discover_games_auto`, `discover_games_multi_file`, `discover_games_zip` |
| `TestParseGameName` | `games::parse_game_name_cases` |
| `TestSkippedGameFilesAreCounted`, `TestDumpGame` | `games::skipped_game_files_are_counted`, `dump_game_finds_the_one_file` |
| `TestDiscoverGamesInEveryKindOfArchive` | `archives::discover_games_in_every_kind_of_archive` (uses the archive crate's `testdata`) |
| `TestArchiveTitlesKeepTheirTags` | `archives::archive_titles_keep_their_tags` |
| `TestScanRemembersWhatArchivesHold` | `archives::scan_remembers_what_archives_hold` |
| `TestHostileGameFilesDontHangAScan` (attack test, unix) | `games::hostile_game_files_dont_hang_a_scan` |
| (new) | `folder::{checksums_and_headers_are_kept, out_of_time_goes_by_name_until_the_next_scan, a_big_folder_comes_in_pieces, the_librarys_own_folder_names_a_console}` |
| `TestNonGamesAreNotGames`, `TestConsoleComesFromTheBytes` | `detect::non_games_are_not_games`, `console_comes_from_the_bytes` |
| `TestArchivesAreNotSortedBySmallFiles`, `TestSetsOfCartridges` | `detect::archives_are_not_sorted_by_small_files`, `sets_of_cartridges` |
| `TestNeedsALookFlow`, `TestDiscsAndDuplicates` | `detect::needs_a_look_flow`, `discs_and_duplicates` |
| `TestVersionsOfOneGameShareATile`, `TestTheOwnersRegionOrderDecidesWhatComesFirst` | `detect::versions_of_one_game_share_a_tile`, `the_owners_region_order_decides_what_comes_first` |
| `TestFilesThatNeedTheOwnersKeysAreGames`, `TestSwitch2ByFolder` | `detect::files_that_need_the_owners_keys_are_games`, `switch2_by_folder` |
| `TestRealGamesFolder` | `real::real_games_folder`, `#[ignore]`; reads `WITTYPLAY_GAMES_FOLDER`, `WITTYPLAY_GAMES_DB`, `WITTYPLAY_GAMES_OUT` as before |

## Parity rows

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-551 (identify a library's files) | full | `games::discover_games_*`, `detect::console_comes_from_the_bytes`, `non_games_are_not_games` |
| PLAY-552 (archives) | elsewhere: wittyplay-archive (this crate only judges what its listing holds) | `archives::discover_games_in_every_kind_of_archive`, `detect::sets_of_cartridges` |
| PLAY-553 (review list and decisions) | full (store); the routes are the module's | `detect::needs_a_look_flow` |
| PLAY-554 (discs and duplicates) | full | `detect::discs_and_duplicates`, `games::discover_games_multi_file` |
| PLAY-555 (versions of one game) | full | `detect::versions_of_one_game_share_a_tile`, `the_owners_region_order_decides_what_comes_first` |
| PLAY-556 (progress, cancel, remembered verdicts) | full | `cancel::*`, `archives::scan_remembers_what_archives_hold` |

## Gaps and deviations

- Go table `game_items` and friends keep their shapes; migration version 5 is the Go number. The module must not give
  another crate's migration the same version (the store sorts by version and skips any at or below the current one).
- `ArchiveIndex` and the verdict plumbing are crate-private; the module reaches them only through `Scan` and `store`.
- Go's gamescan used the global `context`; `Scan` is `Send + Sync` (state behind one mutex), but `add` and `finish`
  serialise on it, as the Go scan did.
- A dev-dependency on `sevenz-rust2` with `compress` is a workaround for `wittyplay-archive`'s Cargo.toml (see
  `wittyplay-meta.md`); remove it with the fix.
- The Go `api` glue that called this package (`scan_glue.go`, `scan_identify.go`, `scan_describe.go`) is not part of
  this crate; the module crate replaces it.
