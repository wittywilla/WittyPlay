# wittyplay-gameid

Port of Go `gameid/` and `gameid/fixture/`. The fixtures are the public module `fixture`, behind the `fixture`
cargo feature (other crates add `features = ["fixture"]` to their dev-dependency).

## Go names to Rust names

| Go | Rust |
|---|---|
| `Kind`, `KindUnknown`..`KindOther` | `Kind::{Unknown, Game, Bios, Update, Dlc, Utility, Audio, Data, Other}`, `Kind::as_str`, `Kind::parse` (serde as the same words) |
| console consts `Sega32X`..`CDI` | `SEGA_32X`, `SEGA_CD`, `SATURN`, `GAMECUBE`, `WII`, `WII_U`, `PS3`, `XBOX`, `SWITCH`, `THREE_DO`, `PCFX`, `NEO_GEO_CD`, `CDI` |
| `Finding` and `Proven()` | `Finding` (snake_case fields, `needs_keys`, `new_only`) and `proven()` |
| `Sniff(io.ReaderAt, size)` | `sniff(&dyn ReadAt, i64)`; trait `ReadAt` is implemented for `&[u8]`, `Vec<u8>`, `File` |
| `SniffHead(b, size)` | `sniff_head`; plus `sniff_bytes(b)` for a whole in-memory file |
| `SniffFile(path)` | `sniff_file(&Path) -> io::Result<Finding>` |
| `CheckFor` | `check_for(console, &dyn ReadAt, size) -> (bool, String)` |
| `ReadSheet`, `ParseSheet`, `Sheet` | `read_sheet`, `parse_sheet(ext, name, impl Read, &Path, &dyn Fn(&Path)->bool)`, `Sheet` (`data` is `Option<PathBuf>`) |
| `ClassifyName`, `TrackNumber`, `DiscIn`, `SerialIn`, `IsSlug`, `Unslug` | `classify_name`, `track_number`, `disc_in`, `serial_in`, `is_slug`, `unslug` |
| `Quality`, `QualityOf`; `QualityPD` | `Quality`, `quality_of`; `Quality::PublicDomain` |
| `PSPKitSerial` | `PSP_KIT_SERIAL` |
| `fixture.NES` ... `fixture.NRO` | `fixture::nes` ... `fixture::nro` (snake_case); `DiscFile{Name,Data}` is `DiscFile::new(name, data)`; `ISO(system, files...)` is `iso(system, &[..])`; `SFO(pairs...)` is `sfo(&[(k, v)])` |
| test helpers `sparse`, `flat` | `fixture::Sparse`, `fixture::flat` (public, for the scanner's tests) |

Kept private as in Go: the per-format sniffers, ISO 9660 reader, compressed-ISO reader (deflate via `flate2`, LZ4
block decoder by hand), SFO parser.

## Go tests to Rust tests

| Go | Rust |
|---|---|
| `TestCartridgesAreProvenByTheirHeaders` | `tests/gameid.rs::cartridges_are_proven_by_their_headers` |
| `TestDiscsAreToldApartByWhatsOnThem` | `discs_are_told_apart_by_whats_on_them` |
| `TestThingsThatAreNotGames` | `things_that_are_not_games` |
| `Test3DSEncryptionIsReadFromTheBytes` | `encryption_3ds_is_read_from_the_bytes` |
| `TestMangledFilesDoNotPanicOrProveAnything` | `mangled_files_do_not_panic_or_prove_anything` |
| `TestSheets` | `sheets` |
| `TestNames` | `names` |
| `TestCheckForTakesAOneBankWonderSwanProgram` | `check_for_takes_a_one_bank_wonderswan_program` |
| `TestAPSPKitProgramIsntTheGameItsStandInIDNames` | `a_psp_kit_program_isnt_the_game_its_stand_in_id_names` |
| `FuzzSniff` | `sniff_survives_the_fuzz_seeds_and_their_mutations` (seeds + fixed-seed mutations, no engine) |
| `FuzzSheet` | `what_a_sheet_names_stays_in_its_folder` |
| `TestNewerConsolesAreProvenByTheirBytes` (27 subtests) | `tests/newer.rs::newer_consoles_are_proven_by_their_bytes` |
| `TestXboxDiscsAreFoundWhereverTheGameStarts` | `xbox_discs_are_found_wherever_the_game_starts` |
| `TestNewerLookalikesProveNothing` | `newer_lookalikes_prove_nothing` |
| `TestMangledNewerFilesDoNotPanic` | `mangled_newer_files_do_not_panic` |
| `TestPS3DiscFolderFile` | `ps3_disc_folder_file` |
| `TestNUPPackage` | `nup_package` |
| `TestRealFolder` | `tests/real.rs::real_folder` (`#[ignore]`, reads `WMS_GAME_FOLDER`, does nothing if unset) |
| (new) | `a_text_file_says_so_and_an_empty_one_is_other`, `check_for_the_headerless_consoles`, `track_numbers_and_slugs`, `compressed::tests::lz4_decodes_literals_and_overlapping_matches` |

## Parity rows

No row in `parity/wittyplay.md` names a `gameid/` file or test; the package is used by `gamescan` and `api` rows
(their crates). Count: 0 rows owned here. Every Go behaviour is ported (full).

## Gaps and differences

- `Sheet.data` is `Option<PathBuf>` and `files` are `PathBuf`s, not strings. Path cleaning is done by hand (no
  `Path::clean` in std) with the same rules as Go's `filepath.Join`/`Rel`: a name leading out of the folder is
  dropped.
- Patterns keep Go's ASCII `\b` and `\s`.
- The `.gcz` check reads a zlib header by hand first (Go's reader rejected a bad header on open; `flate2` is
  lazy), so the same files give the same words.
- A mutation test replaces each fuzz test; they use a fixed-seed generator and run in well under a second.
