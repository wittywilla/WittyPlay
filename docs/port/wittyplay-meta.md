# wittyplay-meta

Port of Go `gamemeta/` and `gamelogos/`. One crate: the gamemeta modules sit flat at the crate root (`names`,
`merge`, `ages`, `igdb`, `rawg`, `tgdb`, `screenscraper`, `retroachievements`, `wikidata`, `libretro`, `rdb`, `rahash`,
`identify`, `platforms`, `client`, `types`, `hooks`) and gamelogos is the module `logos`
(`logos::{Logos, WikimediaLogos, cut_out, make_logo_variants, ...}`).

The crate is a synchronous library (no tokio). It does not open a socket: every request goes through the `Http` trait
(`send(&self, ctx, &Request, max_body) -> Result<Response, String>`, timeout and size cap in the request). The module
plugs in a client that goes through the host's egress proxy (`HTTPS_PROXY`); tests use `http::mock::MockHttp` (a
closure fixture that records requests, with a `down` switch). `Ctx` (cancel, deadline, offline flag) stands in for Go's
`context.Context`. Secrets are passed in at construction and never put in an error or log line (`keys_stay_out_of_errors`).

## Go names to Rust names

| Go | Rust |
|---|---|
| `Source` (and the optional-ability interfaces) | `types::Source` (trait; the optional abilities are default methods) |
| `Query`, `Score`, `Info`, `Candidate`, `AgeRating`, `ArtRef`, `KeyField`, `About`, `Allowance` | same names in `types` |
| `MethodChecksum` ... `MethodManual`, `AcceptScore` | `METHOD_CHECKSUM` ... `METHOD_MANUAL`, `ACCEPT_SCORE` |
| `Merge`, `Answer`, `Credit`, `Merged`, `MaxArt`, `AcceptConfidence`, `RenameConfidence` | `merge::{merge, Answer, Credit, Merged, MAX_ART, ACCEPT_CONFIDENCE, RENAME_CONFIDENCE}` |
| `CleanName`, `SearchTitle`, `NameKey`, `Words`, `NameScore`, `Best`, `RegionRank`, `FirstYear`, `Year`, `NameConfidence`, `NonLatin`, `NativeName`, `EnglishName` | `names::*` (snake_case) |
| `Ages` helpers (`AgeFor`, `NewAge`, `Strictest`, `IsSystem`) | `ages::{age_for, new_age, strictest, is_system}` |
| `Text`, `Line`, `Lines`, `WebAddress`, `UnixDate`, `CleanDate`, `PathEscape`, `QueryEscape` | `client::{text, line, lines, web_address, unix_date, clean_date, path_escape, query_escape, encode_query}` |
| `client` (user agent, size cap, rate gate, meter) | `client::{USER_AGENT, MAX_ANSWER, MAX_TEXT, Gate, Meter, Client, decode, null_default}` |
| `http.Client` | `http::Http` trait, `Request`, `Response` |
| `context.Context` | `Ctx` |
| `IGDB`, `RAWG`, `TGDB`, `ScreenScraper`, `Wikidata`, `RetroAchievements`, `Libretro` | `Igdb`, `Rawg`, `Tgdb`, `ScreenScraper` (+ `ScreenScraperConfig`), `WikidataSource`, `RetroAchievements`, `Libretro` |
| `ParseRDB`, `RDBRecord`, `RDBMaxFile` | `rdb::{parse_rdb, RdbRecord, RDB_MAX_FILE}` |
| `RAHash`, `RAHashName`, `RAConsoles`, `RAMaxSize` | `rahash::{ra_hash, ra_hash_name, ra_consoles, RA_CONSOLES, RA_MAX_SIZE}` |
| `Identifier`, `Identity`, `IdentifyListing`, `DiscSerial` | `identify::{Identifier, Identity, identify_listing, disc_serial}` |
| `SerialForms`, `LibDB`, `LibretroArt`, `ThumbName` | `libretro::{serial_forms, LibDb, LibretroArt, thumb_name}` |
| `ParseReview` | `wikidata::parse_review` |
| `SetPlayed`, `SetSniffSerial` | `hooks::{set_played, set_sniff_serial, played, sniff_serial}` |
| `gamelogos.Service`, `NewService` | `logos::Logos` (`new(db, dir)`, `with_source`, `with_allowed`, `with_report`, `with_gap`) |
| `gamelogos` statuses and kinds | `LOGO_PENDING/FOUND/NONE/TEXT`, `LOGO_CONSOLE/GAME_STUDIO`, `BRAND_LOGO_KINDS`, `valid_logo_kind` |
| `BrandKey`, `CleanBrandName` | `logos::{brand_key, clean_brand_name}` |
| `MakeLogoVariants`, `LogoVariants`, `MaxLogoBytes`, `MaxLogoPixels`, `LogoWidth` | `logos::{make_logo_variants, LogoVariants, MAX_LOGO_BYTES, MAX_LOGO_PIXELS, LOGO_WIDTH}` |
| `CutOut` | `logos::cut_out` (constants `CUT_BACKGROUND`, `CUT_POCKET_FLAT`, `CUT_SPECK`, `EDGE_SHARE`, `EDGE_LIMIT`, `MAX_CUT_OUT_PIXELS` unchanged) |
| `Wikimedia`, `BestLogoFile`, `FreeLogoLicense`, `IsLogoPreview` | `logos::wikimedia::{WikimediaLogos, best_logo_file, free_logo_license, is_logo_preview}`, trait `LogoSource` |
| console photos (`ConsoleWikidata`, variants) | `logos::console_photos::{CONSOLE_WIKIDATA, console_photo_variants, photo_variant_of, console_wikidata_id}` |
| the logo tables (migration in `api/gamedetails_store.go`) | `logos::LOGOS_SCHEMA` (`wittyplay_logos`, `wittyplay_console_photos`, same columns); the module registers it among its migrations |

Hosts, rate limits, retry and backoff, cache lifetimes, size caps and the per-source rules are unchanged: keys are
optional for every source, Wikidata only runs when switched on, the logo fetch only goes to https on wikimedia.org
(never relaxed).

## Go tests to Rust tests

All in `src/tests/` (inline `#[cfg(test)]`, no network, no sound, no port 9797).

| Go | Rust |
|---|---|
| `TestCleanDateWholeParts` | `base::clean_date_whole_parts` |
| `TestCleanName`, `TestSearchTitle`, `TestNameScore` | `base::clean_name_cases`, `search_title_cases`, `name_score_cases` |
| `TestUnknownIsNobody`, `TestAges`, `TestText`, `TestNonLatin` | `base::unknown_is_nobody`, `ages_cases`, `text_and_web_addresses`, `non_latin_cases` |
| `TestMerge`, `TestMergeTakesOtherNamesFromSureSources` | `base::merge_cases`, `merge_takes_other_names_from_sure_sources` (+ `line_keeps_one_short_line`) |
| `FuzzGameParsers` | `files::game_parsers_survive_mutations` (the seeds plus fixed-seed mutations, no engine) |
| `TestParseRDB`, `TestParseRDBHostile` | `files::parse_rdb_reads_records`, `parse_rdb_hostile` |
| `TestRAHashHeaders`, `TestRAHashSizeRules`, `TestRAHashN64ByteOrders`, `TestRAHashArcadeAndRefusals` | `files::ra_hash_headers`, `ra_hash_size_rules`, `ra_hash_n64_byte_orders`, `ra_hash_arcade_and_refusals` |
| `TestIdentifyCartridge`, `TestIdentifyZipReadsOnlyHeaders`, `TestIdentifySevenZip`, `TestDiscSerials` | `files::identify_cartridge`, `identify_zip_reads_only_headers`, `identify_seven_zip`, `disc_serials` |
| `TestLibretroMatching`, `...DownloadsOnce`, `...RefusesBadFile`, `...Art`, `TestSerialForms`, `...ListsStayLoadedAcrossConsoles`, `...PartialListKeptForOfflineLookups` | `libretro::libretro_matching`, `libretro_downloads_once`, `libretro_refuses_bad_file`, `libretro_art`, `serial_forms`, `libretro_lists_stay_loaded_across_consoles`, `libretro_partial_list_kept_for_offline_lookups` |
| `TestIGDB`, `TestIGDBEscapesNames`, `TestRAWG`, `TestTGDB`, `TestScreenScraper`, `TestScreenScraperNeedsADeveloperID` | `igdb_etc::igdb`, `igdb_escapes_names`, `rawg`, `tgdb`, `screen_scraper`, `screen_scraper_needs_a_developer_id` |
| `TestKeysStayOutOfErrors`, `TestRateLimitsAreObeyed`, `TestPacing` | `igdb_etc::keys_stay_out_of_errors`, `rate_limits_are_obeyed`, `pacing` |
| `TestWikidataAsksInBulk`, `TestWikidataBusy`, `TestParseReview` | `igdb_etc::wikidata_asks_in_bulk`, `wikidata_busy`, `parse_review_cases` |
| `TestEveryConsoleCanBeNamed`, `TestCartridgeCodesAreCheckedAgainstTheName`, `TestCleanNameTidiesWhatListsLeaveIn`, `TestNewerConsolesMatchBySerial` | same names in snake_case in `igdb_etc` |
| `TestScreenScraperTitles`, `TestIGDBTitles`, `TestTGDBTitles`, `TestRAWGTitles`, `TestWikidataTitles` | `igdb_etc::screen_scraper_titles`, `other_sources_titles` |
| `TestRetroAchievementsFindsAGameAndItsAchievements`, `...Badges`, `...Keys` | `ra::retro_achievements_finds_a_game_and_its_achievements`, `retro_achievements_badges`, `retro_achievements_keys` |
| `TestCutOutWhiteBackground`, `...LeavesABusyEdge`, `...LeavesATransparentOne`, `...RefusesNonsense` | `logos::cut_out_white_background`, `cut_out_leaves_a_busy_edge`, `cut_out_leaves_a_transparent_one`, `cut_out_refuses_nonsense` |
| `TestLogoVariantsFromTransparency`, `...FromPlainBackground`, `...OpaquePhoto`, `TestLogoRefusesWhatIsNotAPicture` | `logos::logo_variants_from_transparency`, `logo_variants_from_plain_background`, `logo_variants_opaque_photo`, `logo_refuses_what_is_not_a_picture` |
| `TestFreeLogoLicense`, `TestBrandKeyTreatsSpellingsAlike`, `TestBestLogoFile`, `TestLogoClaimsReadBesideOtherProperties` | `logos::free_logo_license_cases`, `brand_key_treats_spellings_alike`, `best_logo_file_cases`, `logo_claims_read_beside_other_properties` |
| `TestLogoServiceAsksNobodyWithoutConsent`, `TestLogoServiceDownloadsAConsoleLogoAfterConsent` | `logos::logo_service_asks_nobody_without_consent`, `logo_service_downloads_a_console_logo_after_consent` |
| none | `logo_service_refuses_a_licence_that_does_not_allow_it`, `picking_by_hand_needs_consent_and_a_fresh_answer`, `the_fetch_only_goes_to_wikimedia`, `console_photo_versions` (added: the Go service had no tests for these) |

70 tests, all passing. `identify_zip_reads_only_headers` and `identify_seven_zip` need the archive worker program
built beside the test program (`cargo build -p wittyplay-archive --bins`); they skip with a note when it is absent.

## Parity rows

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-422 (metadata status) | elsewhere: module api (the status route reads `Source::about`, `Meter` and the key fields, all here) | `igdb_etc::rate_limits_are_obeyed`, `pacing` |
| PLAY-423 (refetch) | elsewhere: module api (calls `merge` over `Source` answers; the logic is here) | `base::merge_cases` |
| PLAY-424 (sources list) | elsewhere: module api (the list is each source's `about()` and `key_fields()`) | `igdb_etc::igdb`, `screen_scraper`, `tgdb`, `rawg` |
| PLAY-425 (save a source's keys) | elsewhere: module api and the host's secret store; sources take their keys at construction | `igdb_etc::keys_stay_out_of_errors` |
| PLAY-426 (test a source) | elsewhere: module api (`Source::test` is here) | `igdb_etc::igdb`, `tgdb`, `rawg`, `screen_scraper` |
| PLAY-562 (metadata worker) | elsewhere: module api (the queue and its worker; every lookup it runs is here) | `libretro::libretro_downloads_once`, `ra::retro_achievements_finds_a_game_and_its_achievements` |
| PLAY-432 (console logo lookup) | full | `logos::logo_service_downloads_a_console_logo_after_consent` |
| PLAY-433 (logo consent) | full | `logos::logo_service_asks_nobody_without_consent`, `picking_by_hand_needs_consent_and_a_fresh_answer` |
| PLAY-434 (logo variants and cut-out) | full | `logos::cut_out_*`, `logo_variants_*` |
| PLAY-435 (licence filter) | full | `logos::free_logo_license_cases`, `logo_service_refuses_a_licence_that_does_not_allow_it` |
| PLAY-568 (logo worker) | partly: the one-thread looker (`Logos::kick`) is here; scheduling it on boot is the module's | `logos::logo_service_downloads_a_console_logo_after_consent` |

## Deviations and gaps

- serde keys are case-sensitive and a wrong-typed field fails the whole decode; Go's decoder matched case-insensitively
  and kept going. `client::null_default` reproduces Go's tolerance of `null`.
- `web_address` returns the trimmed original unless it has whitespace or `#` (re-encoding left it identical in Go).
  `rank_region` is cast to `i32`.
- Wikidata with an empty cache folder skips the cache (Go wrote `./{console}.json`).
- ScreenScraper's built-in developer id and password were Go `ldflags`; here they are `option_env!("WITTYPLAY_SS_DEVID")`
  and `WITTYPLAY_SS_DEVPASSWORD` at build time; `screen_scraper_needs_a_developer_id` branches on `built_in_dev()`.
- The Go `gamelogos` `Client` override that let a test bypass the host check is not ported: the mock answers by path on
  a real wikimedia host, and the host check is never relaxed.
- `Logos::kick` uses one thread for the whole queue, with a `running` flag (no thread per item).
- The crate has its own `gopath` (Go `path` semantics) because `wittyplay_core::gopath` is crate-private.
- The dev-dependency `sevenz-rust2` with the `compress` feature is a workaround: `wittyplay-archive` enables brotli
  without `compress`, which sevenz-rust2 0.19.4 does not build alone. Fix it in `wittyplay-archive/Cargo.toml`, then
  delete the dev-dependency here (and in `wittyplay-scan`).
