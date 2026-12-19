# wittyplay-patch

Port of Go `patch/`. IPS and BPS patches, with the same limits (64 MB patch, 512 MB output, IPS work cap of 1 GB) and the same messages.

## Names

| Go | Rust |
|---|---|
| `MaxPatch`, `MaxOutput`, `IPS`, `BPS` | `MAX_PATCH`, `MAX_OUTPUT`, `IPS`, `BPS` |
| `ErrSource` | `Error::Source` (also `ERR_SOURCE`) |
| other `errors.New` values | `Error::Other(String)`; `Display` gives the same words |
| `Detect(p) (string, error)` | `detect(&[u8]) -> Result<&'static str, Error>` |
| `Apply(game, p)` | `apply(&[u8], &[u8]) -> Result<Vec<u8>, Error>` |
| `applyIPS`, `applyBPS`, `checkBPS`, `bpsReader` | private, same names in snake_case |

## Tests

| Go test | Rust test |
|---|---|
| TestIPSWritesAndRepeats | ips_writes_and_repeats |
| TestIPSCanCut | ips_can_cut |
| TestIPSThatKeepsWritingIsRefused | ips_that_keeps_writing_is_refused |
| TestIPSRefusesDamage | ips_refuses_damage |
| TestBPSAllActions | bps_all_actions |
| TestBPSCopiesFromElsewhereInTheSource | bps_copies_from_elsewhere_in_the_source |
| TestBPSKnowsTheWrongGame | bps_knows_the_wrong_game |
| TestBPSChecksItsOwnWork | bps_checks_its_own_work |
| TestBPSHostileActions | bps_hostile_actions |
| TestSizesAreLimited | sizes_are_limited |
| TestOtherFilesAreRefused | other_files_are_refused |
| TestRandomPatchesNeverPanic | random_patches_never_panic (fixed-seed xorshift) |
| FuzzApply | fuzz_apply_fixed_mutations (truncations and bit flips of both seeds) |

## Parity rows

| Row | Status | Rust test |
|---|---|---|
| PLAY-542 | full | bps_all_actions, ips_writes_and_repeats, ips_can_cut, bps_knows_the_wrong_game, bps_checks_its_own_work |

## Gaps

None.
