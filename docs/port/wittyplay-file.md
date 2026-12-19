# wittyplay-file

Port of Go `wittyplayfile/`. The `.wittyplay` format, versions 1 and 2, bare JSON and ZIP archive, byte-compatible both ways (unknown fields kept at every level, lowest version written, version never lowered, `manifest.json` stored first, pictures stored, same content gives same bytes).

## Decisions

- Pictures are checked from their header alone (type and size), as Go's `image.DecodeConfig` does, by a small pure-Rust reader for PNG (chunk CRCs, palette rule), JPEG (SOF scan) and WebP (VP8, VP8L, VP8X). No `image` crate, so no pixel decoder is linked: smaller, faster to start.
- ZIP through the `zip` crate (deflate, pure Rust). Rules as Go: at most 256 members, plain names, no duplicates (case-insensitive), no encrypted members, stored or deflated only, no links, per-member and total unpacked caps, ratio cap over 1 MB.
- JSON through serde. Structs with `unknown` keep the fields they don't know (sorted on write, as Go). Maps are written in key order. Output is indented 2 spaces and ends in a newline.
- Regular expressions are hand-written matchers (no `regex` crate).
- Dates: own RFC 3339 parser and UTC writer.

## Names

| Go | Rust |
|---|---|
| `Version`, `Ext`, `MediaType`, `MaxSize`, `MaxGames`, `MaxConsoles`, `MaxName`, `MaxText` | `VERSION`, `EXT`, `MEDIA_TYPE`, `MAX_SIZE`, `MAX_GAMES`, `MAX_CONSOLES`, `MAX_NAME`, `MAX_TEXT` |
| `Picture*`, `Label*`, `CaseAuto`, `CaseStyles`, `Media`, `KnownCase` | `PICTURE_*`, `LABEL_*`, `CASE_AUTO`, `CASE_STYLES`, `MEDIA`, `known_case` |
| `Look`, `Match`, `Game`, `Doc`, `Extra` | same; `Game.match_`, `Look.extra` |
| `Read`, `Parse`, `ParseManifest` | `Doc::read`, `Doc::parse`, `Doc::parse_manifest` |
| `Doc.Validate/Encode/EncodeArchive/EncodeAny/Tidy/Stamp/NeedsArchive/MinVersion/Newer/For/Localize` | `validate/encode/encode_archive/encode_any/tidy/stamp/needs_archive/min_version/newer/for_game/localize` |
| `SetImage/AddImage/RemoveImage/ShowFirst/AddScreenshot` | same, snake_case |
| `Look.Over/Empty`, `Match.Matches` | `over/is_empty`, `matches` |
| `Error`, `Problem`, `ErrTooBig` | `Error::{Problems, TooBig, Message, Io}`, `Problem{where_, what}` |
| `About, Details, Players, Identity, FileID, Play, Cheat, Saves, Authorship, Tool, Translation` | same (`FileId`) |
| `Pictures`, `Artwork` (`First`) | `Pictures`, `Artwork` (`first`) |
| `Controls, ControlSet, PlayerControls, Hotkeys, Hotkey, Turbo, Analog` | same; `Controls::for_console`, `ControlSet::over/player` |
| `Targets, TargetID, Devices, HotkeyActions, ArtworkRoles, MaxPlayers` | `TARGETS, target_id, DEVICES, HOTKEY_ACTIONS, ARTWORK_ROLES, MAX_PLAYERS` |
| `ParseGamepad`, `PadBinding.String` | `parse_gamepad`, `Display` |
| archive consts, `IsArchive`, `ValidMemberName`, `CheckImage`, `ImageType`, `ImageExts` | `MAX_FILE`…, `is_archive`, `valid_member_name`, `check_image`, `image_type`, `IMAGE_EXTS` |
| `Verdict`, `Facts`, `Compare`, `Hash`, `IdentityOf`, `Identity.Wanted`, `MaxHashed` | `Verdict`, `Facts`, `compare`, `hash`, `identity_of`, `Identity::wanted`, `MAX_HASHED` |

## Tests

| Go test | Rust test |
|---|---|
| TestParseExample | parse_example |
| TestUnknownFieldsKept | unknown_fields_kept |
| TestRefused | refused |
| TestUnknownCaseKept | unknown_case_kept |
| TestBOM | bom |
| TestSpecAgrees | spec_agrees |
| TestCasesPerMedium | cases_per_medium |
| TestArchiveRoundTrip | archive_round_trip |
| TestLowestVersionWritten | lowest_version_written |
| TestVersionNeverLowered | version_never_lowered |
| TestNewerFileKept | newer_file_kept |
| TestSeveralPicturesARole | several_pictures_a_role |
| TestV2UnknownKept | v2_unknown_kept |
| TestV2Refused | v2_refused |
| TestArchiveRefused | archive_refused |
| TestControlsForConsole | controls_for_console |
| TestGamepadBindings | gamepad_bindings |
| TestLocalize | localize |
| TestIdentity | identity |
| TestSpecGameExample | spec_game_example |
| FuzzParse | fuzz_parse_fixed_mutations |
| FuzzValidMemberName | fuzz_valid_member_name_fixed_inputs |
| FuzzParseGamepad | fuzz_parse_gamepad_fixed_inputs |
| (new) | image_headers, json_shape |

## Parity rows

| Row | Status | Rust test |
|---|---|---|
| PLAY-558 | full | archive_round_trip, newer_file_kept, lowest_version_written, version_never_lowered, parse_example |

## Gaps

- Duplicate keys inside the typed parts (game, controls...) are refused by serde; Go took the last. Duplicate top-level keys take the last, as Go.
- Unknown values keep their JSON meaning but not their exact text (a number such as `1.0` or a huge integer is rewritten by serde_json).
- A header-only picture check cannot see damage inside the pixel data (neither could the Go).
- JSON text is not HTML-escaped on write (Go wrote `<`); both read the same.
