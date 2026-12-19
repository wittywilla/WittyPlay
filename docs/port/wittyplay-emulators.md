# Port notes: wittyplay-emulators

Crate `crates/wittyplay-emulators` (branch `rust-0.10-emulators`). Ports the Go packages `emulators` and
`emulators/configfile` and, added after, `emulators/inputmap` (see the last section). The built-in list and the ten settings
schemas moved unchanged to `crates/wittyplay-emulators/data/`.

## Shape

- Library, synchronous. The installer runs on a worker thread; cancelling is a `Cancel` token.
- Downloads go through the `Fetcher` trait (`get(&FetchRequest) -> Result<FetchResponse>`). The module plugs in
  its HTTP client (through the host egress proxy; `proxy_from_env()` reads HTTPS_PROXY / HTTP_PROXY). The fetcher
  must call `check_redirect` for every redirect. The installer also re-checks the final URL.
- Pure Rust unpacking: zip, tar.gz, tar.xz (lzma-rust2), 7z (sevenz-rust2), AppImage, dmg (macOS only, through
  `hdiutil`; elsewhere refused in words).
- Settings files are written through `cap-std` directory handles (the Go code used `os.Root`).

## Go name to Rust name

| Go | Rust |
|---|---|
| `emulators.Builtin/Find/FindBuiltin/ForSystem` | `builtin / find / find_builtin / for_system` |
| `Manifest, Emulator, Artifact, Image, Requires, BiosFile, Placement` | same names (`catalog`) |
| `Emulator.For/Base/Here/Plays` | `for_platform / base / here / plays` |
| `Parse`, `Manifest.Validate` | `parse`, `Manifest::validate` |
| `SafeURL, CheckURL` | `safe_url, check_url` (+ `clean_url_error`) |
| `Installer, NewInstaller` | `Installer, Installer::new / with_fetcher` |
| `Installer.Install/Uninstall/List/Get` | `install(&Cancel, &Emulator) / uninstall / list / get` |
| `context.Context` | `Cancel` |
| `http.Client`, `CheckRedirect` | `Fetcher`, `check_redirect`, `proxy_from_env` |
| `Installed`, `Progress` | same |
| `Manual, Identify, IdentifyFor, Detect, RegisterManual, LoadManualFile` | `manual::*` (same names, snake case) |
| `Own, OwnID, CheckOwn, SetOwn, OwnList, LoadOwn, SaveOwn` | `own::*` |
| `Setting, Choice, Apply, IniTarget, FileTarget, CheckSettings` | `settings::*` |
| `Values, CleanValues, Effective, Offered, Plan, Applied.WriteFiles, EditINI, Store` | `Values, clean_values, effective, offered, plan, Applied::write_files, edit_ini, Store` |
| `GeneratedSettings/GeneratedVersion/FullSchema/Discover/SettingLabel/SettingKey/Sensitive` | `schemas::*` snake case |
| `configfile.Apply/Entries/SameValue/Known/Formats/Edit/Entry/Value` | `configfile::apply/entries/same_value/known/FORMATS/Edit/Entry/Value` |
| `unpack*`, `copyTree` | `unpack::unpack`, `unpack::copy_tree` |
| `fileVersion` (windows) | `version::file_version` (pure Rust PE resource scan) |

## Go test to Rust test (all in `src/tests.rs` unless noted)

| Go | Rust |
|---|---|
| TestBuiltinManifestIsValid | `builtin_manifest_is_valid`, `builtin_emulator_rows` |
| TestManifestRejectsBadEntries | `manifest_rejects_bad_entries` |
| TestInstallZipAndUninstall | `install_zip_and_uninstall` |
| TestInstallAppImage | `install_app_image` |
| TestInstallTarGz | `install_tar_gz` |
| TestInstallRefusals | `install_refusals` |
| TestInstallOversize | `install_oversize` |
| TestZipSlipAndLinks | `zip_slip_and_links` (+ `install_7z_and_its_refusals`) |
| TestIdentifyByName / MacApp / ManualInstalls | `identify_by_name / identify_mac_app / manual_installs` |
| TestBuiltinDownloadsArePinned | `builtin_downloads_are_pinned` |
| TestInstallCarriesOn | `install_carries_on` |
| TestInstallHoldsTheSize | `install_holds_the_size` |
| TestInstallForWhereEmulatorsRun | `install_for_where_emulators_run` |
| TestSettingsAreChecked | `settings_are_checked`, `setting_values_clean_each_kind` |
| TestEditINI | `edit_ini_keeps_the_file` |
| TestSettingsFilesStayInTheirFolder | `settings_files_stay_in_their_folder` (unix) |
| TestSettingsStore | `settings_store` |
| TestURLsLoseLoginsAndQueries | `urls_lose_logins_and_queries` |
| TestGeneratedSchemas | `generated_schemas` |
| TestFullSchema | `full_schema_lays_curated_over_generated` |
| TestDiscover | `discover_finds_what_the_list_lacks` |
| TestFileTargets / AreChecked | `file_targets_write_each_format`, `file_targets_are_checked` |
| TestSettingLabel / SettingKey | `setting_labels`, `setting_keys` |
| TestPCSX2MultitapIsOffered | `pcsx2_multitap_is_offered` |
| configfile TestApply / ApplyRefuses / Entries / ApplyJSONLists | `configfile::tests::apply_table / apply_refuses / entries_of_each_format / apply_json_lists` |
| configfile Fuzz* | `configfile::tests::fuzz_ini / toml / yaml / xml / json` (fixed mutations) |

New tests: `install_tar_xz`, `install_7z_and_its_refusals`, `install_stops_when_cancelled`,
`install_refuses_an_address_the_fetcher_strays_from`, `a_disk_image_outside_a_mac_is_refused`,
`copy_tree_holds_a_folder_to_the_archive_rules`, `own_programs`, `catalog_helpers`, `manual_*`, unit tests in
`util` and `version`, `go_number_helpers`.

## Parity rows

| Row | Status | Rust test(s) |
|---|---|---|
| PLAY-187 .. PLAY-197 (the 11 built-in emulators) | full | `builtin_emulator_rows`, `builtin_manifest_is_valid`, `generated_schemas` |
| PLAY-499 install from downloads with a pinned hash | full | `install_app_image`, `install_zip_and_uninstall`, `builtin_downloads_are_pinned` |
| PLAY-500 display / stream (KasmVNC, pipe) | partly: the constants and manifest validation are here; running the stream is elsewhere: wittyplay-stream | `manifest_rejects_bad_entries` |
| PLAY-501 settings file editing (configfile) | full | `configfile::tests::apply_table` and the rest of that module; files that are not UTF-8: `bytes_that_are_not_changed_round_trip` (Latin-1 in every format), `utf16_files_are_edited_as_utf16` |

Counts: 13 full (PLAY-187..197, 499, 501), 1 partly/elsewhere (PLAY-500), 0 missing.

## Gaps and deliberate differences

- Numbers: JSON floats are written as `1.0` where Go wrote `1`; hex floats are not parsed.
- I/O error text differs from Go's.
- Go fuzz tests became fixed-mutation tests. Go tests using types serde cannot hold were replaced (NaN / infinity).
- `is_print` approximates Go's `unicode.IsPrint`.
- Windows file version is read by scanning the PE resource section for the fixed-info signature.
- Go consumers (`rpc/docker.go`, `emulators/inputmap`) no longer compile against the deleted Go packages; they are
  replaced by the later ports (rpc, api crates). `cmd/wittyplay-emuschema` is now the `wittyplay-emuschema` crate
  (`docs/port/wittyplay-emuschema.md`).

## inputmap (`emulators/inputmap`, ported by the archive helper)

Module `inputmap` of this crate (`src/inputmap/`: `mod.rs`, `hostkeys.rs`, `table.rs`, `tests.rs`). It depends on
`configfile` (its `Value` type is the target's value) and on `wittyplay-inputagent` (the `KeyMap` type, `BUTTONS` and,
in tests, `default_keys`). The Go files are deleted from the branch. Nothing else in this crate was changed (only
`pub mod inputmap;` in `lib.rs` and the dependency in `Cargo.toml`).

| Go | Rust |
|---|---|
| `KeyMap` | `inputmap::KeyMap` (the agent's own type) |
| `Target{File, Format, Path, Value}` | `Target{file, format, path, value}`; an empty `path` is a whole file; `value` is `configfile::Value` |
| `Supported, SupportedOn, Players` | `supported, supported_on, players` |
| `Targets(emulator, goos, keys)` | `targets(emulator, goos, &keys) -> Result<_, InputMapError>` |
| `Reserved` | `reserved` (returns `Vec<String>`, empty for none) |
| `HostKey, SDLScancode, QtKey` | `host_key, sdl_scancode, qt_key` |
| `hostKey` and its table | `HostKeyInfo` (private table in `hostkeys.rs`) |
| `allOS` | `ALL_OS` |
| the ten emulator values (`pcsx2` .. `lichii`) | functions in `table.rs`, registered in a map |

| Go test | Rust test (in `inputmap::tests`) |
|---|---|
| `TestDefaultKeysMapEverywhere` | `default_keys_map_everywhere` |
| `TestPlayers` | `the_players_each_emulator_has` |
| `TestRefusals` | `refusals` |
| `TestSpotChecks` | `spot_checks` |
| `TestRyujinxInputConfig` | `ryujinx_input_config` |
| `TestLichiiControls` | `lichii_controls` |
| `TestCemuProfile` | `cemu_profile` |
| `TestFlycastCutsOffOlderBinds` | `flycast_cuts_off_older_binds` |
| `TestReserved` | `reserved_keys` |
| `TestHostKey` | `host_keys` |
| `TestTable` | `the_table_has_no_two_keys_alike` |

Parity row: PLAY-502 (map the keyboard and controller to a standalone emulator's inputs): full, all 11 tests above.

Gaps: the `inputmap` JSON test compares a whitespace-stripped file, since `configfile` writes its own spacing; a
`Reserved` result is an empty list instead of `nil`. The crate now pulls in `wittyplay-inputagent` (and with it tokio)
because the Go package imported the agent's `KeyMap`.

## Files that are not UTF-8 (configfile)

The Go worked on bytes, so the bytes an edit did not touch always came back as they were. The Rust parsers work on `&str`,
so `configfile::decode` and `encode` do the same losslessly at the edge: a file with a UTF-16 byte order mark is read as UTF-16
and written back as UTF-16 with the same mark and byte order; any other file that is not valid UTF-8 (Latin-1, a code page) has
each stray byte held as a private-use character (U+F780..U+F7FF) while it is parsed, and the same byte is written back.
What an edit adds is UTF-8, as in the Go. `entries` shows a stray byte as its Latin-1 letter. Refused: UTF-16 that is not
well-formed, a file that is not UTF-8 and also uses those private-use characters, and an edit whose path or value uses them.
UTF-16 without a mark is not detected (it has NULs and is treated as stray bytes). An XML file whose own declaration names
another encoding is refused as in the Go ("Decoder.CharsetReader is nil"). The fix also removed a latent panic in `parse_float`
(a non-ASCII start was sliced by bytes).
