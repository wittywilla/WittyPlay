# Port notes: wittyplay-emuschema

Crate `crates/wittyplay-emuschema` (branch `rust-0.10-nogo-emuschema`). Ports the Go developer tool
`cmd/wittyplay-emuschema` (main.go, gen.go, cpp.go and one extractor per emulator) and its tests. The Go folder is
deleted. The tool reads each standalone emulator's source over HTTPS at a pinned tag and writes `<id>.json`; the
files it writes are the ones `crates/wittyplay-emulators/data/schemas` holds and `wittyplay-emulators` reads
(`schemas.rs`).

Run it with `cargo run -p wittyplay-emuschema` (every emulator) or
`cargo run -p wittyplay-emuschema -- -emulator dolphin -cache /tmp/emusrc`. Flags are the Go ones: `-emulator`
(default `all`), `-out` (default `crates/wittyplay-emulators/data/schemas`, relative to where it is run, so run it
from the repository root) and `-cache` (a folder to keep fetched source in and read from next time). One or two
dashes and `-flag=value` work, as in Go's `flag`.

## Shape

- Library plus a thin `src/main.rs`. Modules: `cpp` (the C++ reading), `build` (options to settings), one module
  per emulator, `net` (the HTTPS client), `lib.rs` (the source table, fetch, run, command line).
- The types are `wittyplay-emulators`' own: `Setting`, `Choice`, `Apply`, `FileTarget`, `SchemaFile`, `offered`,
  `setting_label`, `setting_key`, `sensitive`, `Setting::clean`, `configfile::entries` (xemu). Nothing is redefined.
- Fetching goes through the `Fetch` trait (`get(url) -> Result<Vec<u8>>`); `Http` is the one network
  implementation (ureq 3 with rustls and ring, as `crates/wittyplay/src/net.rs`; a minute per request). Tests give
  the code a table of fixtures instead. No dependency is new to `Cargo.lock` except the crate itself.
- `gen.go` is `build.rs` here, because `gen` is a reserved word in edition 2024.
- The output is written by `render`: `serde_json` pretty-printed with two spaces and a closing line break, with a
  number that has no fraction written as an integer (`1`, not `1.0`), which is how Go wrote it.

## Go name to Rust name

| Go | Rust |
|---|---|
| `main.go`: `main` (flags, loop, exit code) | `cli`, `parse_args`, `Args`, `main.rs` |
| `sources` map (repo, tag, files, extract, prefix, raw, home), `versions` | `SOURCES` (`Source`), `source(id)` |
| `run` | `run` (+ `Source::schema`, `render`, `Report`) |
| `fetch` (cache, URL, 8 MiB limit) | `fetch`, `Source::url`, `Fetch`, `Http::get`, `MAX_FILE` |
| `fileOf` | `file_of` (and `file` for a path read exactly) |
| `option` struct | `Opt` (`build.rs`); `Default any` is `Dflt` (`Bool`, `Num`, `Str`) |
| `userWords`, `advancedWords`, `words`, `hasWord` | `USER_WORDS`, `ADVANCED_WORDS`, `words`, `has_word` |
| `groupLabel` | `group_label` |
| `settings` | `settings` |
| `enumChoices`, `isSentinel`, `trimEnumPrefix` | `enum_choices`, `is_sentinel`, `trim_enum_prefix` |
| `number`, `boolean` | `number`, `boolean` |
| `stripComments` | `cpp::strip_comments` |
| `cppDefined`, `cppUndefined`, `cppValues`, `cppCond` | `DEFINED`, `UNDEFINED`, `macro_value`, `cpp::cond` |
| `evalBool`, `boolParser` | `eval_bool`, `BoolParser` |
| `preprocess` | `cpp::preprocess` |
| `enumerator`, `parseEnums` | `Enumerator`, `parse_enums` |
| `splitTop` | `split_top` |
| `parseConsts` | `parse_consts` (adds to a map) and `consts_of` (a new one) |
| `evalNum`, `numParser`, `binPrec`, `lookupConst` | `eval_num`, `NumParser`, `bin_prec`, `lookup_const` |
| `cString` | `c_string` |
| `dolphinFiles/Info/Prefix`, `extractDolphin`, `dolphinOptions`, `dolphinGroup` | `dolphin::FILES / INFO / prefix / extract / options / group` |
| `extractPCSX2`, `pcsx2Options`, `isIntType`, `lastName`, `enumConsts`, `braceBody`, `structBody`, `pcsx2Constructor`, `pcsx2Member`, `pcsx2Assigned`, `pcsx2Names` | `pcsx2::extract / options / is_int_type / last_name / enum_consts / brace_body / struct_body / constructor / member_decl / assigned / names_of` |
| `extractPPSSPP`, `ppssppBlockType`, `ppssppOptions`, `parenBody` | `ppsspp::extract / block_type / options / paren_body` |
| `extractMelonDS`, `melondsEnumOf` | `melonds::extract / enum_of` |
| `extractFlycast`, `flycastGroups` | `flycast::extract / group_of` |
| `extractXemu`, `flowList`, `hasPathPrefix` | `xemu::extract / flow_list / has_path_prefix` |
| `extractCemu`, `cemuMember` | `cemu::extract / member_of` |
| `extractRPCS3`, `rpcs3Option`, `rpcs3Formats` | `rpcs3::extract / option / formats` |
| `extractRyujinx`, `ryujinxSnake`, `ryujinxChoices`, `ryujinxLabel` | `ryujinx::extract / snake / choices / label_of` |
| `extractLichii` | `lichii::extract` |

## Go test to Rust test (all in `src/tests.rs`; fixtures copied verbatim into `src/fixtures.rs`)

| Go | Rust |
|---|---|
| `TestDolphin` | `dolphin` |
| `TestPCSX2` | `pcsx2` |
| `TestPPSSPP` | `ppsspp` |
| `TestMelonDS` | `melonds` |
| `TestFlycast` | `flycast` |
| `TestXemu` | `xemu` |
| `TestRPCS3` | `rpcs3` |
| `TestCemu` | `cemu` |
| `TestRyujinx` (including the snake-case table) | `ryujinx` |
| `TestLichii` | `lichii` |
| `TestEvalNum` | `eval_num_reads_what_a_default_is_written_as` |
| `TestPreprocess` | `preprocess_keeps_what_a_linux_build_compiles` |

Go had no test against the checked-in schemas. Rust adds, none of them needing the network:

| Rust test | What it checks |
|---|---|
| `addresses_are_the_pinned_tags` | the GitHub and Ryujinx forge addresses |
| `fetch_reads_the_cache_before_the_network`, `fetch_refuses_a_file_larger_than_any_source_file` | the `-cache` layout and the size limit |
| `run_writes_the_schema_file`, `run_fails_with_the_address_that_failed` | `run` end to end on a fixture `Fetch` |
| `render_writes_a_whole_number_without_a_fraction` | the number layout |
| `the_checked_in_schemas_are_what_render_writes` | each file in `data/schemas` parses and `render` gives back the same bytes |
| `every_checked_in_schema_names_the_tag_it_was_read_at` | the source table and the checked-in files agree (ids, version, source address) |
| `the_command_line`, `a_bad_command_line_is_refused_before_anything_is_read` | flags |
| `regenerating_makes_the_checked_in_schemas` | `#[ignore]`d: reads every source over the network and compares with the checked-in files |

## Differences and gaps

- Rust's `regex` matches `\w` and `\s` as Unicode classes where Go's RE2 does ASCII. The sources read are ASCII in
  the places these patterns look at, so the results are the same; a non-ASCII identifier would differ.
- Go's `flag` exits 0 on `-h`; this exits 2 with the usage text. Anything that isn't a flag is refused (Go ignored
  it).
- `fetch` follows ureq's redirect limit (5) where Go's client followed 10. There is no `PublicOnly` resolver (the
  module's client has one): this is a developer tool run by hand.
- A regenerated file can differ from Go's in how an exponent float is written (`1e-7` against `1e-07`); none of
  the checked-in files has one.
- Go's encoder wrote `<`, `>` and `&` in a string as `<` and so on; `serde_json` writes them as they are. None
  of the checked-in files holds one.
- Go panicked on `SettingsWrapEnumEx(x, "k")` with no third argument and on an empty member name; Rust skips the
  call.
- Go ranged over maps in random order for the places that add enum constants to a map and for `fileOf`; Rust does
  too (`HashMap`), so a name two enums share could resolve either way, as before.
- Not verified without a compiler (nothing was built on the machine that wrote this): the whole crate. Build and
  run its tests, and run `cargo test -p wittyplay-emuschema -- --ignored` once with network access to check that a
  regenerated schema equals the checked-in one.
