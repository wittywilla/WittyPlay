# Foundation: wittyplay-engine, wittyplay-ipc, wittyplay-core

One doc for the three crates. They are the base the other WittyPlay crates build on:

| Crate | Go it replaces | What it holds |
|---|---|---|
| `wittyplay-engine` | `engine/` | The core-facing types: pixel formats, pad/pointer/motion state, the `Engine` trait and its optional abilities |
| `wittyplay-ipc` | `ipc/` | The wire protocol between the module and the sandboxed runner, byte for byte as before |
| `wittyplay-core` | the root package (`*.go` at the repo root) | Consoles, settings, controls, profiles, custom settings files and consoles, cheats, BIOS, traits, 3DS, encrypted, libdragon, layouts, manifest bits |

The Go that was ported is deleted. `module.json` and `testdata/resolve.json` stay at the repo root because the web player and other Go read them; each crate copy lives under `crates/wittyplay-core/` (see Gaps).

## Tests

98 Rust tests: 3 engine, 15 ipc, 80 core. The core tests are in `crates/wittyplay-core/tests/`:

* the ported Go tests (`consoles_settings`, `custom`, `customconsoles`, `profiles`, `traits`, `files`);
* `golden.rs`, which compares the Rust tables and checks with files written by running the real Go code before it was removed (`tests/golden/*.json`: consoles, settings and presets, every console's pad, touch layouts, keys and options, known controllers, traits and start options per core and resolution, core fixes, detection, 114 settings-file cases with and without offered options, 34 custom-console cases, 19 control checks);
* `parity.rs`, data-driven over every parity row: every settings key, default, range and value list, every console's file types, shared types, folder names, cores, emulators and BIOS files, every core's licence, every pad (fixtures in `tests/parity/*.json`, written from the rows);
* `rows.rs`, for rows about behaviour (default layouts, defaults, BIOS help, profile limits).

Run: `cargo test -p wittyplay-engine -p wittyplay-ipc -p wittyplay-core`.

## Go name to Rust name

Rust style: snake_case functions, CamelCase types, SCREAMING constants. A Go `*T` that may be nil is `Option<T>`; `error` is `Result<_, String>` (the message is the Go message) unless stated.

### engine

| Go | Rust |
|---|---|
| `FormatXRGB8888`, `Format0RGB1555`, `FormatRGB565`, `FormatNV12` | `FORMAT_*` |
| `BytesPerPixel`, `FrameSize`, `ValidSize` | `bytes_per_pixel`, `frame_size`, `valid_size` |
| `MaxPorts`, `Button*` | `MAX_PORTS`, `BUTTON_*` |
| `PadState`, `PointerState`, `MotionState`, `AVInfo`, `SystemInfo`, `DeviceType`, `PortDevices`, `Option`, `ProbeDetails` | `PadState`, `PointerState`, `MotionState`, `AvInfo`, `SystemInfo`, `DeviceType`, `PortDevices`, `EngineOption`, `ProbeDetails` |
| `Handlers` (func fields) | `Handlers` (`Option<Box<dyn FnMut..>>` fields) |
| `Engine` interface and optional interfaces (`Discs`, `Devices`, `Options`, `Cheats`, `Output`, `FrameFinisher`, `StateInto`, `Prober`) | trait `Engine` with default-`None` accessors for each optional ability, and one trait for each ability |

### ipc

| Go | Rust |
|---|---|
| `Version`, `Msg*`, `Cmd*`, size limits, `Limit` | `VERSION`, `MSG_*`, `CMD_*`, limits, `limit()` |
| `Read`/`Reader.Next`, `Write` | `Reader::read_message` (renamed: `next` is an iterator name), `write` |
| `Load`, `Ready`, `PortDevices`, `DeviceType`, `Event`, `Option`, `OptionSet`, `Cheat`, `Control`, `RunStats`, `Probe` | same names; `Option` is `CoreOption` |
| `VideoHeader.Append`, `ParseVideo` | `VideoHeader::append`, `parse_video` |
| `FrameTiming`, `ParseFrameTiming` | `FrameTiming`, `parse_frame_timing` |
| `Input`, `ParseInput`, `ParseTriggers`, `InputStamp` | `Input`, `parse_input`, `parse_triggers`, `input_stamp` |
| `Touch`, `ParseTouches`, `Motion`, `ParseMotion`, `ParsePointer` | `Touch`, `parse_touches`, `Motion`, `parse_motion`, `parse_pointer` |

### core

| Go | Rust (module) |
|---|---|
| `Consoles`, `Console`, `Core`, `BIOS`, `All`, `ByID`, `Detect`, `ByExtension`, `KnownExtension`, `ValidLibraryConsole`, `Auto`, `TestConsole`, `CoreLicense`, `IsNonCommercial`, `NonCommercialName`, `NonCommercialLicense`, `SetCustomConsoles`, `CustomConsoles` | `CONSOLES`, `Console`, `Core`, `Bios`, `all`, `by_id`, `detect`, `by_extension`, `known_extension`, `valid_library_console`, `AUTO`, `TEST_CONSOLE`, `core_license`, `is_non_commercial`, `non_commercial_name`, `non_commercial_license`, `set_custom_consoles`, `custom_consoles` (`consoles`) |
| `Settings`, `Setting`, `Choice`, `SettingFor`, `CleanValue`, `BuiltinPresets`, `Preset`, `Layer`, `Layer.Patch`, `NamedLayer`, `Resolve`, `Resolved`, `Issue`, `OptionInfo`, `CheckOptions`, `Limits`, `ControlFor`, `CustomControl`, `Level*`, `Kind*`, `Group*`, `Max*` | `SETTINGS`, `Setting`, `Choice`, `setting_for`, `clean_value`, `BUILTIN_PRESETS`, `Preset`, `Layer`, `Layer::patch`, `NamedLayer`, `resolve`, `Resolved`, `Issue`, `OptionInfo`, `check_options`, `Limits`, `control_for`, `CustomControl`, `LEVEL_*`, `KIND_*`, `GROUP_*`, `MAX_*` (`settings`) |
| `Pad`, `PadLayout`, `PadButton`, `Controls`, `Control`, `Targets`, `Target`, `Binding`, `Binding.check`, `DefaultGamepad[For]`, `DefaultKeyboard[For]`, `DefaultRemote`, `Placement`, `TouchLayout`, `DefaultTouch`, `CleanControl`, `Landscape`, `Portrait`, `Kind*`, `MaxControlSize`, `StickKey`, `DPadKey`, `Retro*`, `Stick*` | `pad_for`, `PadLayout`, `PadButton`, `controls`, `Control`, `targets`, `Target`, `Binding`, `Binding::check`, `default_gamepad[_for]`, `default_keyboard[_for]`, `default_remote`, `Placement`, `TouchLayout`, `default_touch`, `clean_control`, `LANDSCAPE`, `PORTRAIT`, `KIND_GAMEPAD/KEYBOARD/TOUCH`, `MAX_CONTROL_SIZE`, `STICK_KEY`, `DPAD_KEY`, `RETRO_*`, `STICK_*` (`controls`) |
| `Profile`, `ProfileOptions`, `CleanProfile`, `ResolveProfile`, `EffectiveMap`, `EffectiveKeys`, `EffectiveOptions`, `DefaultOptions`, `ParseProfileFile`, `ProfileFile`, `ProfileFormat`, `Max*` | same in snake_case (`profiles`) |
| `KnownControllers`, `ControllerData`, `KnownPad`, `RawLayout` | `known_controllers`, `ControllerData`, `KnownPad`, `RawLayout` (`layouts`) |
| `ParseCustom`, `CustomInput`, `CustomReport`, `MaxCustom*`, `Layer.Document` | `parse_custom`, `CustomInput`, `CustomReport`, `MAX_CUSTOM_*`, `Layer::document` (`custom`; the Go `json.Decoder` token reader it depends on is `jsondec`, private) |
| `CustomConsole`, `ParseCustomConsole`, `Validate`, `CustomConsoleInput`, `IsCustomConsole`, `CustomPrefix`, `MaxCustomConsole*` | `CustomConsole`, `parse_custom_console`, `CustomConsole::validate`, `custom_console_input`, `is_custom_console`, `CUSTOM_PREFIX`, `MAX_CUSTOM_CONSOLE*` (`customconsoles`) |
| `Cheat`, `CleanCheats`, `ParseCheatFile`, `Max*` | `Cheat`, `clean_cheats`, `parse_cheat_file`, `cheats_for_core`, `MAX_*` (`cheats`) |
| `MissingBIOS`, `BIOSHelp`, `CollectBIOS` | `missing_bios`, `bios_help`, `wanted_bios` (`bios`; the module installs them) |
| `CoreFixes`, `CoreFix` | `CORE_FIXES`, `CoreFix`, `fixes_for` (`corefixes`) |
| `CoreOptions` | `core_options` (`coreoptions`) |
| `Traits`, `CoreTraits`, `BIOSRule`, `RunnerArgs`, `RunnerArgsWith`, `StartOptions`, `DefaultResolution`, `IsBIOSFile`, the fastmem file | `traits`, `CoreTraits`, `BiosRule`, `runner_args`, `runner_args_with`, `start_options`, `default_resolution`, `is_bios_file`, `cfg!` in `traits` |
| `Inspect3DS`, `ThreeDSFile`, `CopyProgram`, `NeedsCopy`, `ErrEncrypted3DS`, `NewThreeDSOption` | `inspect_3ds`, `ThreeDsFile`, `copy_program`, `needs_copy`, `ERR_ENCRYPTED_3DS`, `NEW_3DS_OPTION` (`threeds`) |
| `Refusal`, `RefusalForCore`, `ErrPlayLoneBin`, `ErrPlayBinWithCue` | `refusal`, `refusal_for_core`, `ERR_PLAY_LONE_BIN`, `ERR_PLAY_BIN_WITH_CUE` (`encrypted`) |
| `IsLibdragon`, `LibdragonOptions` | `is_libdragon`, `libdragon_options` (`libdragon`) |
| Satellaview constants | `SATELLAVIEW_BIOS`, `SATELLAVIEW_CORE`, `is_satellaview` (`satellaview`) |
| `ManifestJSON` | `module::MANIFEST_JSON`, `module::manifest()` |
| Go path functions (`path.Clean`, `Dir`, `Base`, `Ext`) | `gopath::{clean, dir, base, ext}` (Detect depends on Go's exact path rules) |

## Go test to Rust test

| Go test | Rust test (file `tests/` unless stated) |
|---|---|
| `TestDetect`, `TestExtensionsBelongToOneConsole`, `TestValidLibraryConsole` | `consoles_settings`: `detect`, `extensions_belong_to_one_console`, `valid_library_console_cases` |
| `TestEveryConsoleHasACompleteLayout`, `TestTouchSticks`, `TestCleanControl` | `consoles_settings`: `every_console_has_a_complete_layout`, `touch_sticks`, `clean_control_cases` |
| `TestCoreFixes` | `consoles_settings::core_fixes` |
| `TestEverySettingIsSound`, `TestTheMostSpecificLevelWins`, `TestStaleValuesAreIgnoredWhenResolved`, `TestPatchChangesOnlyWhatsGood`, `TestControlIsHeldToTheServersLimits`, `TestCheatsAreCheckedAndFilesRead`, `TestSettingsSurviveAStorageRoundTrip` | `consoles_settings`: `every_setting_is_sound`, `the_most_specific_level_wins`, `stale_values_are_ignored_when_resolved`, `patch_changes_only_whats_good`, `control_is_held_to_the_servers_limits`, `cheats_are_checked_and_files_read`, `settings_survive_a_storage_round_trip` |
| `TestACompleteFileIsRead`, `TestALayerSurvivesBecomingAFile`, `TestMistakesAreShownAtTheirLine` (14 subtests), `TestUnknownThingsAreReportedAsIgnored`, `TestHostileFiles` (18 subtests), `TestNothingButKnownThingsComeOut`, `TestPresetsAreLimitedAndNamed` | `custom`: `a_complete_file_is_read`, `a_layer_survives_becoming_a_file`, `mistakes_are_shown_at_their_line`, `unknown_things_are_reported_as_ignored`, `hostile_files`, `nothing_but_known_things_come_out`, `presets_are_limited_and_named` (subtests are loops that name the case in the failure) |
| `FuzzParseCustom` | `custom::parse_custom_survives_mutations` (every seed with each byte replaced, removed or inserted, and cut short) |
| `TestCustomConsoleFromJSON`, `TestCustomConsoleRefusals` (27 subtests), `TestCustomConsolesAreFoundAndStaySeparate`, `TestCustomConsoleEditKeepsItsID`, `TestNonCommercialNames` | `customconsoles`: `custom_console_from_json`, `custom_console_refusals`, `custom_consoles_are_found_and_stay_separate`, `custom_console_edit_keeps_its_id`, `non_commercial_names` |
| `TestResolveOrder`, `TestEffectiveMap`, `TestEffectiveKeys`, `TestConsoleDefaults`, `TestCleanProfile`, `TestParseProfileFile`, `TestKnownControllersAreWellFormed` | `profiles`: `resolve_order`, `effective_map_cases`, `effective_keys_cases`, `console_defaults`, `clean_profile_cases`, `parse_profile_file_cases`, `known_controllers_are_well_formed` |
| `TestDetectBracketedFolders`, `TestEveryConsolePlayable`, `TestRunnerArgs`, `TestStartOptions`, `TestTraitsGPU`, `TestCollectBIOS`, `TestCollectBIOSOptionalFiles`, `TestIsBIOSFile`, `TestRunnerArgsAskForSharedMemoryOnlyWhenNeeded`, `TestBeetleLynxNeedsItsBootROM` | `traits`: `detect_bracketed_folders`, `every_console_playable`, `runner_args_per_core`, `start_options_resolution`, `traits_gpu`, `collect_bios_copies_what_a_core_wants`, `collect_bios_optional_files`, `is_bios_file_cases`, `shared_memory_only_when_needed`, `beetle_lynx_needs_its_boot_rom` |
| `TestInspect3DS`, `TestInspectCIARefusesLies`, `TestCopyProgramOutOfPackage`, `TestCopyUnflaggedProgram` | `files`: `inspect_3ds_cases`, `inspect_cia_refuses_lies`, `copy_program_out_of_package`, `copy_unflagged_program` |
| `TestRefusal`, `TestRefusalForCore` | `files`: `refusal_cases`, `refusal_for_core_cases` |
| `TestLibdragonIsFoundInEveryByteOrder`, `TestOtherFilesAreNotLibdragon`, `TestARealLibdragonFile` | `files`: `libdragon_is_found_in_every_byte_order`, `other_files_are_not_libdragon`, `a_real_libdragon_file` (skipped without `WITTYPLAY_LIBDRAGON_ROM`, as before) |
| `TestManifestNamesThisProtocol` (ipc) | `files::manifest_names_this_protocol` |
| `TestManifestFitsThisServer` | not ported (see Gaps) |
| ipc: `TestRoundTrip`, `TestReaderRefusesLies`, `TestParseVideo`, `TestParseInput`, `TestParsePointer`, `TestInputWithAndWithoutTriggers`, `TestParseVideoNV12`, `TestTouchesAreReadOnlyWhenWhole`, `TestMotionIsInTheUnitsCoresTake`, `FuzzInputMessages` | `wittyplay-ipc` `src/tests.rs`: `round_trip`, `reader_refuses_lies`, `parse_video_cases`, `parse_input_cases`, `parse_pointer_cases`, `input_with_and_without_triggers`, `parse_video_nv12`, `touches_are_read_only_when_whole`, `motion_is_in_the_units_cores_take`, `input_messages_survive_mutations` (plus new: `wire_format_is_type_then_u32_le_length`, `stamped_input_carries_its_number`, `frame_timing_round_trips`, `json_shapes_match_the_go`, `version_names_the_protocol`) |
| engine | `wittyplay-engine` `src/lib.rs`: `frame_sizes`, `nv12_sizes`, `button_bits_follow_retropad` (the Go had no tests) |

New in Rust (no Go test): `golden::*` (10), `parity::*` (6), `rows::*` (10).

## Parity rows

209 rows: 150 full, 59 partly, 0 elsewhere-only. The "partly" rows are rows whose behaviour is shared between this crate and a later one: this crate holds the data and the checks; the named crate does the rest. Crate names are those of the port plan.

| Row | Status | Rust tests |
|---|---|---|
| PLAY-001 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-002 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-003 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-004 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-005 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-006 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-007 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-008 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-009 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-010 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-011 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-012 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-013 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-014 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-015 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-016 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-017 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-018 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-019 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-020 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-021 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-022 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-023 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-024 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-025 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-026 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-027 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-028 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-029 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-030 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-031 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-032 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-033 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-034 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-035 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-036 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-037 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-038 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-039 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-040 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-041 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-042 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-043 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-044 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-045 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-046 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-047 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-048 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-049 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-050 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-051 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-052 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-053 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-054 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-055 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-056 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-057 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-058 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-059 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-060 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-061 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-062 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-063 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-064 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-065 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-066 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-067 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-068 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-069 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-070 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-071 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-072 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-073 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-074 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-075 | full | `parity::every_setting_row_matches_the_table`, `consoles_settings::every_setting_is_sound`, `golden::settings_match_go` |
| PLAY-076 | full | `parity::every_preset_row_matches_the_table`, `golden::settings_match_go` |
| PLAY-077 | full | `parity::every_preset_row_matches_the_table`, `golden::settings_match_go` |
| PLAY-078 | full | `parity::every_preset_row_matches_the_table`, `golden::settings_match_go` |
| PLAY-079 | full | `parity::every_preset_row_matches_the_table`, `golden::settings_match_go` |
| PLAY-080 | full | `parity::every_preset_row_matches_the_table`, `golden::settings_match_go` |
| PLAY-081 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-082 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-083 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-084 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-085 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-086 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-087 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-088 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-089 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-090 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-091 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-092 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-093 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-094 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-095 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-096 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-097 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-098 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-099 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-100 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-101 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-102 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-103 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-104 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-105 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-106 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-107 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-108 | full | `parity::every_console_row_matches_the_table`, `golden::consoles_match_go`, `consoles_settings::detect`, `traits::detect_bracketed_folders` |
| PLAY-109 | partly: the hidden console here; the server flag that shows it is elsewhere: wittyplay-api | `parity::every_console_row_matches_the_table`, `consoles_settings::valid_library_console_cases` |
| PLAY-110 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-111 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-112 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-113 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-114 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-115 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-116 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-117 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-118 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-119 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-120 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-121 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-122 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-123 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-124 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-125 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-126 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-127 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-128 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-129 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-130 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-131 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-132 | full (the row text leaves out the Wii Remote buttons 1 and 2, which the table, as the Go did, lists under meta) | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-133 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-134 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-135 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-136 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-137 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-138 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-139 | full | `parity::every_pad_row_matches_the_table`, `golden::pads_match_go`, `consoles_settings::every_console_has_a_complete_layout` |
| PLAY-140 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-141 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-142 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-143 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-144 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-145 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-146 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-147 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-148 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-149 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-150 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-151 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-152 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-153 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-154 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-155 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-156 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-157 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-158 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-159 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-160 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-161 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-162 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-163 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-164 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-165 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-166 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-167 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-168 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-169 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-170 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-171 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-172 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-173 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-174 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-175 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-176 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-177 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-178 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-179 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-180 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-181 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-182 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-183 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-184 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-185 | partly: name, licence and consoles here; strength, note and installing are elsewhere: wittyplay-cores | `parity::every_core_row_matches_the_table` |
| PLAY-186 | full | `parity::non_commercial_cores_are_named_and_never_offered`, `customconsoles::non_commercial_names` |
| PLAY-504 | full | `rows::play_504_default_gamepad_layout`, `golden::pads_match_go` |
| PLAY-505 | full (the row says GameCube-style layouts move the D-pad too; the Go and the Rust only do it for the Nintendo 64) | `rows::play_505_default_keyboard_layout`, `golden::pads_match_go` |
| PLAY-506 | full | `rows::play_506_default_remote_layout` |
| PLAY-507 | full | `rows::play_507_default_controller_behaviour`, `profiles::console_defaults` |
| PLAY-508 | partly: the default layouts here; layouts saved per device are elsewhere: wittyplay-store | `rows::play_508_touch_layouts`, `consoles_settings::touch_sticks`, `consoles_settings::clean_control_cases`, `golden::clean_control_matches_go` |
| PLAY-510 | partly: checking, resolving, importing and exporting here; storing and the HTTP calls are elsewhere: wittyplay-store, wittyplay-api | `profiles::clean_profile_cases`, `profiles::resolve_order`, `profiles::parse_profile_file_cases`, `rows::play_510_profile_limits` |
| PLAY-511 | partly: the table here; the HTTP answer and its cache are elsewhere: wittyplay-api | `rows::play_511_known_controllers`, `profiles::known_controllers_are_well_formed`, `golden::known_controllers_match_go` |
| PLAY-524 | partly: the setting here; what it does to a game is elsewhere: wittyplay-stream | `parity::every_setting_row_matches_the_table` |
| PLAY-530 | partly: the setting here; what it does to a game is elsewhere: wittyplay-stream | `parity::every_setting_row_matches_the_table` |
| PLAY-531 | partly: the setting and its options here; drawing the numbers is elsewhere: wittyplay-host | `parity::every_setting_row_matches_the_table` |
| PLAY-532 | partly: the hotkey settings here; taking and keeping the screenshot is elsewhere: wittyplay-stream, wittyplay-store | `parity::every_setting_row_matches_the_table` |
| PLAY-538 | full | `custom::mistakes_are_shown_at_their_line`, `custom::unknown_things_are_reported_as_ignored`, `custom::hostile_files`, `custom::presets_are_limited_and_named`, `golden::settings_files_match_go` |
| PLAY-539 | partly: resolving the layers here; storing the server and person layers is elsewhere: wittyplay-store | `consoles_settings::the_most_specific_level_wins`, `consoles_settings::stale_values_are_ignored_when_resolved`, `consoles_settings::settings_survive_a_storage_round_trip` |
| PLAY-540 | full | `custom::a_complete_file_is_read`, `custom::a_layer_survives_becoming_a_file` |
| PLAY-541 | partly: reading, checking and limiting here; giving cheats to the core is elsewhere: wittyplay-runner | `consoles_settings::cheats_are_checked_and_files_read` |
| PLAY-544 | full | `rows::play_544_ps2_bios`, `traits::a_bios_a_core_can_use_goes_where_it_looks` |
| PLAY-545 | full | `files::refusal_cases`, `files::refusal_for_core_cases` |
| PLAY-546 | full | `files::inspect_3ds_cases`, `files::inspect_cia_refuses_lies`, `files::copy_program_out_of_package`, `files::copy_unflagged_program` |
| PLAY-547 | partly: recognising the file and its options here; the graphics-card check and its message are elsewhere: wittyplay-api | `files::libdragon_is_found_in_every_byte_order`, `files::other_files_are_not_libdragon` |
| PLAY-548 | partly: the BIOS name, the .bs check and the optional entry here; starting a game on its region BIOS is elsewhere: wittyplay-api | `rows::play_548_satellaview` |
| PLAY-550 | partly: the help text per BIOS file here; showing it is elsewhere: wittyplay-api | `rows::play_550_every_bios_file_says_what_it_is_for`, `traits::is_bios_file_cases` |
| PLAY-601 | full | `wittyplay-ipc: parse_input_cases`, `parse_pointer_cases`, `input_messages_survive_mutations` |
| PLAY-602 | full | `wittyplay-ipc: parse_video_cases`, `parse_video_nv12`, `reader_refuses_lies`, `frame_timing_round_trips` |

## Gaps and notes

* **Manifest.** `module.json` is embedded (`module::MANIFEST_JSON`) and parsed only for `id`, `version` and `capabilities.ipc`, which is what the tests need. The API 6 manifest plumbing (the `wittymodule` package: `ParseManifest`, `Supports`, `MinAPI`, `API`) is not ported, so `TestManifestFitsThisServer` has no Rust test. `module.json` is replaced by `witty.json` later.
* **Copied, not moved.** `module.json` and `testdata/resolve.json` are still at the repo root (the web player's TypeScript tests read `resolve.json`, and Go packages that remain read `module.json`); the crate holds copies. Delete the root ones when those readers go.
* **Remaining Go packages break.** Other Go packages that import the root package no longer build here; they are ported by the other crates.
* **JSON message text from the Go decoder.** Settings-file errors for broken JSON (`This isn't valid JSON here: ...`) follow the classic Go 1.26 scanner words and positions (the `go.mod` version). The golden files were written by Go 1.27, whose JSON package words some of these differently (`in string` for `in string literal`, a different column for a missing comma, a trailing comma named as a comma rather than a brace). `golden::settings_files_match_go` therefore checks that those files are refused at the same line with the same opening words, and everything else (layers, documents, ignored things, every other error) exactly. `parse_custom_console` words the decoder errors it wraps (`this isn't a console as JSON: ...`) as the Go did for the cases in the golden file (end of input, unknown field); other obscure decoder messages may differ in their tail.
* **Numbers.** Go prints a whole float as `1`, Rust as `1.0`; the settings values are `serde_json::Value`, so a whole number written as `1.0` in a stored file reads back equal, and `Placement` and profile floats use a `go_f64` writer so documents print as the Go did. Touch positions computed by the layout code can differ from Go's in the last digit (Go fuses multiply and add on arm64); the golden compare allows 1e-9.
* **`null` and empty lists.** Go writes a nil slice as `null` and an empty one as `[]`; Rust writes `[]` or leaves the field out as the Go `omitempty` tags did. The golden compare treats them alike.
* **Parity row text that disagrees with the code.** PLAY-056 to PLAY-064 say the pad hotkey list has "33 names"; the Go list (and the Rust) has 16 values. PLAY-132 omits the Wii meta buttons. PLAY-505 says GameCube layouts move the D-pad to T/G/F/H; only the Nintendo 64 does. The tests assert what the Go does.
* **Row 109** (test console hidden unless the server reports a flag): the flag is the API's job.
* **Global custom-console list.** `set_custom_consoles` replaces an `Arc<Vec<Console>>` behind an `RwLock`; tests that set it take a lock because the list is process-wide, as the Go package variable was.
* **Real files.** `a_real_libdragon_file` needs a game of the owner's and is skipped without it. No test uses real games, sound, the network or port 9797.
* **Engine.** The Go `engine` had no tests; the three Rust tests check the size and button helpers. Optional abilities are default-`None` accessors on the `Engine` trait instead of interface assertions.
