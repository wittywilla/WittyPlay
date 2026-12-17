# Port notes: wittyplay-archive

Crate `crates/wittyplay-archive` (branch `rust-0.10-archive`). Ports the Go package `gamearchive`: reading the
archives game collections come in, choosing the game inside, and unpacking it into a cache. The Go files, tests and
`testdata` are deleted from the branch; the fixture archives (made by the real 7-Zip and RAR tools) moved to
`crates/wittyplay-archive/testdata/`.

## Shape

- The library is sync for reading headers (`Lister`, `list`) and async on tokio for unpacking and the cache
  (`unpack`, `Cache`). `Cache::new` is sync; `prepare` spawns a task, so it needs a runtime.
- **Everything that decodes an archive runs in a worker process**, as in Go: the program starts itself again with
  `--wms-archive-worker list|unpack [dst]`. The worker calls `wittyplay_hostsandbox::confine` first, then
  `claim_stdout`, then `apply` (4096 MB address space; the unpack worker is also confined to its output folder).
  The environment is cleared, stderr is null, and on Windows the child has no console window and a below-normal
  priority. `list` workers are long-lived (one JSON line each way per archive, 32 MB line cap, 60 s default wait);
  `unpack` workers do one job, send progress lines and then one finish line, and exit when the server closes
  their stdin before answering.
- **`worker_main()`**: the program that uses this crate (the module binary, or the game runner) calls
  `wittyplay_archive::worker_main()` first thing in `main`. It does nothing unless argv is a worker's; then it runs
  the worker and exits the process. `set_worker_program(path)` points the library at a different program, and the
  tiny `wittyplay-archive-worker` binary in this crate is such a program (the integration tests use it through
  `CARGO_BIN_EXE_wittyplay-archive-worker`; a host that cannot call `worker_main` can ship it).
- Writing is done through `cap-std` (`Dir`), which plays the part of Go's `os.Root`: no name can leave the folder.
- Decoders (pure Rust apart from the zstd method inside a 7z, which is the C `zstd` crate; no unRAR source):

| Format | Crate | Notes |
|---|---|---|
| zip | `zip` 4 | the directory is checked first by `zipsafe` (a port of the Go check); method 93 (zstd) goes through `ruzstd` |
| 7z (and `.7z.001` sets) | `sevenz-rust2` 0.19 | a `MultiVolume` reader joins the parts; AES shows as "encrypted"; methods LZMA, LZMA2, PPMd, BZip2, Deflate, LZ4, and the 7-Zip-zstd methods zstd (the C `zstd` crate, the one non-Rust decoder here) and brotli (pure Rust); tests `a_7z_packed_with_zstd_or_brotli_unpacks` on the py7zr-made `testdata/zstd.7z` and `brotli.7z` |
| rar (RAR 4 and 5, solid, volumes) | `rars` 0.13 (Apache-2.0) | clean implementation of the published format; header-encrypted archives show as "encrypted" |
| tar | `tar` | |
| gz / tgz | `flate2` (`MultiGzDecoder`) | the name in the header is read by our own parser (Latin-1, as Go) |
| bz2 / tbz2 / tbz | `bzip2` | |
| xz / txz | `lzma-rust2` | |
| zst / tzst | `ruzstd` | window capped at 2 GiB |

## Go name to Rust name

| Go | Rust |
|---|---|
| `List(path)` | `list(&Path)` |
| `Lister, NewLister, Lister.List/Close` | `Lister` (`new`, `with_timeout`, `list`, `peek`, `close`) |
| `Listing, Entry` | `Listing, Entry` |
| `Want, Plan, Choose, ChooseEntry, HoldsGame, Score` | `Want, Plan, choose, choose_entry, holds_game, score` |
| `ErrNoGame` | `Error::NoGame` |
| `ArchiveError`, `ErrEncrypted/ErrUnsafe/ErrTooBig/ErrTooMany/ErrDamaged/ErrMethod/ErrNoSpace/ErrUnavailable` | `ArchiveError`, `ERR_ENCRYPTED` .. `ERR_UNAVAILABLE`; `Error::Archive(..)` |
| `CodeOf, errors.Is, Transient` | `Error::code, Error::is, Error::transient` |
| `errWorkerGone` | `Error::WorkerGone` |
| `context.Canceled` | `Error::Cancelled` |
| `MaxEntries, MaxUnpacked, MaxRatio, ratioFloor` | `MAX_ENTRIES, MAX_UNPACKED, MAX_RATIO, RATIO_FLOOR` |
| `IsArchive, BaseName, IsLaterVolume` | `is_archive, base_name, is_later_volume` |
| `cleanName` | `names::clean_name` (private) |
| `Unpack(ctx, ...)`, `unpackIn`, `unpackFile` | `unpack(&CancellationToken, ..)`, `worker::unpack_in`, `unpack::unpack_file` |
| `Written` | `Written` |
| `PeekSize`, `peek*` | `PEEK_SIZE`, `peek::*` |
| `RunWorker`, `workerMain` | `worker_main` |
| `SetWorkerPath` | `set_worker_program` |
| `ScanBudget` | `SCAN_BUDGET` |
| `Cache{Dir, Limit}, Cache.Prepare/PrepareEntry/Acquire/AcquireEntry/Clear/Used/Close` | `Cache::new(dir, limit_fn)`, `prepare / prepare_entry / acquire / acquire_entry / clear / used / close` |
| `Status`, `stateReady/Waiting/Reading/Unpacking/Failed` | `Status`, `STATE_READY` etc. |
| the release func from `Acquire` | `Lease` (`release()` or drop) |
| `maxJobs, failureMemory, freeReserve, abandonAfter` | `MAX_JOBS, FAILURE_MEMORY, FREE_RESERVE, ABANDON_AFTER` |
| `diskFree, freeBytes` | `Cache::set_disk_free` (tests), `free_bytes` |
| `checkReferences, fixList, findFile, writePlaylist` | `refs::check_references` and helpers (private) |
| `ParseRegions, ValidRegionOrder, SetRegionOrder, RegionOrder, RankRegion*` | `region::*` (`valid_region_order, set_region_order, rank_region` public) |
| `zipCheck, zipCheckNames, zipLimits` | `zipsafe::zip_check, zip_check_names, ZipLimits` |
| `goSafe` (goroutines.go) | tokio tasks; a panic in a job's task is caught by its `JoinHandle` and reported as "this archive could not be unpacked" |
| `worker_unix.go, worker_windows.go` | `worker::worker_command` (`creation_flags` on Windows); `confine` (Windows) is `wittyplay_hostsandbox::confine_worker`, called first in both worker modes: below-normal priority, a job object with the worker's memory limit, one active process, kill on close |

## Go test to Rust test

| Go test | Rust test |
|---|---|
| `TestListsEveryFormat` | `tests/archive.rs: lists_every_format` |
| `TestEveryCompressionPlays` | `every_compression_unpacks` |
| `TestSmallFilesTakeLittleMemory` | `tests/memory.rs: small_files_take_little_memory` (the worker's peak memory, measured; see below), and `small_files_decode_whatever_the_compression` (the correctness check) |
| `TestSplit7zSetsOpenThroughTheFirstPart` | `split_7z_sets_open_through_the_first_part`, `tests/cache.rs: split_7z_through_the_cache_and_a_missing_part` |
| `TestLinksAreNeverListed` | `links_are_never_listed` |
| `TestPasswordProtectedArchivesAreSaidToBe` | `password_protected_archives_are_said_to_be` |
| `TestNamesThatClimbOutAreRefused` | `names_that_climb_out_are_refused`, `names::names_that_climb_out_are_unsafe`, `names::good_names_are_fine` |
| `TestWritingCantLeaveTheFolder` | `unpack::writing_cant_leave_the_folder` |
| `TestTooManyEntries` | `too_many_entries` |
| `TestAbsurdSizes` | `absurd_declared_sizes`, `list::far_more_out_than_in_is_refused` |
| `TestLyingArchivesStopAtTheLimit` | `lying_archives_stop_at_the_limit` |
| `TestAnArchiveThatKillsTheWorkerOnlyKillsTheWorker` | `an_archive_that_kills_the_worker_only_kills_the_worker` |
| `TestListerWorksThroughManyAndSurvivesRubbish` | `the_lister_works_through_many_and_survives_rubbish` |
| `TestScanBudgetStopsAtAGlance` | `the_scan_budget_stops_at_a_glance` |
| `TestBaseName` | `names::base_name_strips_what_makes_an_archive`, `names::is_archive_follows_the_suffixes` |
| `TestChoose` | `plan::choose_cases` |
| `TestChooseAmongMergedVersions` | `plan::choose_among_merged_versions` |
| `TestTheOwnersRegionOrderChoosesAmongVersions` | `plan::the_owners_region_order_chooses_among_versions` |
| `TestDiscsSortNaturally` | `plan::discs_sort_naturally` |
| `TestSetsPlayTheirMainGame` | `plan::sets_play_their_main_game` |
| `TestDescriptorsAreCheckedAndCorrected` | `refs::descriptors_are_checked_and_corrected` |
| `TestUnpacksADiscWithEveryTrack` | `tests/cache.rs: unpacks_a_disc_with_every_track` |
| `TestSeveralDiscsBecomeAPlaylist` | `several_discs_become_a_playlist` |
| `TestCartridgeNameIsStable` | `cartridge_name_is_stable` |
| `TestEveryOtherFormatPlays` | `every_other_format_plays` |
| `TestRenamedArchivesStillOpen` | `renamed_archives_still_open` |
| `TestReusedAndNotUnpackedTwice` | `reused_and_not_unpacked_twice` |
| `TestPartlyUnpackedIsNeverUsed` | `partly_unpacked_is_never_used` |
| `TestOldestGoFirstAndPlayingStays` | `oldest_go_first_and_playing_stays` |
| `TestClearGivesTheSpaceBack` | `clear_gives_the_space_back` |
| `TestTooLargeForTheCache` | `too_large_for_the_cache` |
| `TestUnknownSizesKeepToTheFreeSpace` | `unknown_sizes_keep_to_the_free_space` |
| `TestClearAnswersForWhatCantBePlayed` | `clear_answers_for_what_cant_be_played` |
| `TestPrepareFollowsTheUnpack` | `prepare_follows_the_unpack` |
| `TestGivingUpLeavesTheUnpackRunning` | `giving_up_leaves_the_unpack_running` |
| `TestClosingStopsAnUnpack` | `closing_stops_an_unpack` |
| `TestAbandonedUnpacksStop` | `abandoned_unpacks_stop` |
| `TestWorkerAnswersOnlyWithCodes` | `error::errors_answer_only_with_codes`, `list::the_listing_is_checked_again_on_this_side` |
| `TestAPanicWhileUnpackingEndsOnlyThatGame` | `a_panic_while_unpacking_ends_only_that_game` |
| `TestRegionRankFollowsTheOrder` / `OnlyReadsWholeWords` / `RankFile` / `SettingIsChecked` | `region::region_rank_follows_the_order / region_rank_only_reads_whole_words / region_rank_file / region_setting_is_checked` |
| `TestZipCheck` | `zipsafe::zip_check_limits` |
| `TestZipADecoyInTheCommentDoesntHideTheDirectory` | `zipsafe::a_decoy_in_the_comment_doesnt_hide_the_directory` |
| `TestZipZip64` | `zipsafe::zip64` |
| `TestZipCheckNames` | `zipsafe::zip_check_names_limits` |
| `FuzzCleanName` | `names::clean_name_only_returns_local_paths` (fixed names) |
| `FuzzCheckReferences` | `refs::check_references_survives_odd_lists` |
| `FuzzListFile` | `list::list_file_survives_mutations` (the seeds, plus the real 7z and rar with each third byte flipped or the file cut) |
| `FuzzCheck` | `zipsafe::check_survives_mutations` |

New tests: `split_rar_sets_open_through_the_first_part`, `peeking_reads_the_start_of_a_file`,
`plan::choose_entry_takes_the_picked_file`, `refs::check_references_survives_odd_lists`.

Counts: 23 unit tests, 15 tests in `tests/archive.rs`, 18 in `tests/cache.rs`: 56 in all. The cache suite ran 50 times in a
row without a failure after the worker's exit race (below) was fixed.

## Parity rows

Found with `grep 'gamearchive/'` in `docs/plans/parity/wittyplay.md`.

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-410 `GET /games/{id}/versions` | partly: the choosing of versions inside an archive and the discs (`choose`) is here; the route is elsewhere: the module's API crate | `plan::choose_among_merged_versions`, `plan::sets_play_their_main_game` |
| PLAY-411 `PUT /games/{id}/version` | partly: `choose_entry` and `Cache::acquire_entry` honour a picked entry; the route is elsewhere: the module's API crate | `plan::choose_cases`, `plan::choose_entry_takes_the_picked_file` |
| PLAY-466 region order setting | partly: the list is parsed, checked and used (`valid_region_order`, `set_region_order`, `rank_region`); the setting itself is stored elsewhere: the module's settings crate | `region::region_setting_is_checked`, `plan::the_owners_region_order_chooses_among_versions` |
| PLAY-476 unpacked-games space setting | partly: the cache honours any limit given and says how to raise it ("Settings, Consoles & cores"); the setting (1 to 100000 GB) is validated elsewhere: the module's settings crate | `tests/cache.rs: too_large_for_the_cache`, `lying_archives_stop_at_the_limit` |
| PLAY-552 read games inside archives | full | `lists_every_format`, `every_compression_unpacks`, `links_are_never_listed`, `names_that_climb_out_are_refused`, `too_many_entries`, `absurd_declared_sizes`, `zipsafe::*` |
| PLAY-561 region order for each library | partly: `rank_region_in` takes an order per call, so each library's order can be passed; choosing a library's own order is elsewhere: the module's API crate | `region::region_rank_follows_the_order`, `region::region_rank_file` |
| PLAY-581 keep the cache under its limit | full | `oldest_go_first_and_playing_stays`, `clear_gives_the_space_back`, `unknown_sizes_keep_to_the_free_space` |

## Public API another crate needs

`worker_main()` (call first in `main`), `set_worker_program(path)`, `list(path)`, `Lister`, `choose / choose_entry`
(give a `Plan`), `unpack(..)`, `Cache` (`new / prepare / prepare_entry / acquire / acquire_entry / clear / used /
close`, `Lease`), `Status` with `STATE_*`, `Error` with `ERR_*`, `set_region_order / valid_region_order /
rank_region`, `is_archive / base_name / is_later_volume`, `free_bytes`. `Cache::acquire` needs a tokio runtime.
A few `#[doc(hidden)]` methods on `Cache` (`builds`, `set_abandon_in`, `set_before_build`, `clear_before_build`,
`set_disk_free`, `hold_slots`, `jobs`, `clear_failed`, `key_for`) exist only for tests.

## The memory test

The Go test counted what the decoder allocated (under 128 MB to read a few KB). The decoding is done by a worker process
here, and counting allocations needs an unsafe global allocator, so the test measures the worker instead: it unpacks small
gz, xz and zstd files and the 7z fixtures (LZMA, zstd, brotli) and reads the operating system's record of the largest
resident set of the children the test process has waited for (`getrusage(RUSAGE_CHILDREN)`, through the `nix` crate as a
Unix dev-dependency, safe to call), which must stay under the same 128 MB. It runs in a file of its own with one test, so
no other test's worker is among those children; it first checks nothing had been waited for, and last that something was
measured (a worker peaks at about 4 MB on macOS). A low limit on the worker was not used: the limit is a constant of the worker, and a
way to change it from outside would be a way to weaken it. The test is Unix only; Windows has no such record for a waited child.

## Gaps and deliberate differences

- **macOS memory limit.** `confine`/`apply` set `RLIMIT_DATA`, which macOS barely enforces. A header that claims
  billions of files makes the 7z reader fill the 4 GB it is allowed before it fails, so
  `an_archive_that_kills_the_worker_only_kills_the_worker` gives its lister a 5 second wait. On Linux (the platform
  that matters for servers) the address-space limit stops it at once. Fixing it for good needs a header check
  before decoding or a cap in `sevenz-rust2`.
- `rars` is a young crate. It reads every fixture the Go tests used (RAR 5 stored, compressed, solid, split
  volumes, links, locked content), and is Apache-2.0, written from the format description, not from unRAR.
  RAR with a password on its headers is reported as encrypted (as Go did).
- `zip_check_names` and its limits (`max_name`, `max_folders`) are ported and tested but not called on real
  archives, exactly as in Go (only the directory-size check ran there too).
- The zip reader accepts what `zip` 4 accepts: a few odd archives Go's `archive/zip` read (for example some
  Unix-extra-field quirks) may differ. The directory checks (entry count, directory size, the decoy-in-comment
  rule) are the Go ones.
- gz header names are read as Latin-1, as Go does.
- The unpack worker's watcher thread (which ends the process when the server closes its stdin) must not fire once
  the answer is sent: the worker closes its stdout before exiting, so the server's close could win the race and
  turn a finished unpack into exit status 1. It is guarded by an `answered` flag.
- Windows is untested on this (macOS) host. The Windows code paths are small (`creation_flags`, rename retries).
- Go consumers (`gamescan`, `gamemeta`) still import the deleted Go package until their own ports land.
