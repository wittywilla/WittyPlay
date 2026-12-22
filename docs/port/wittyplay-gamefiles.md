# wittyplay-gamefiles

Port of Go `gamefiles/`: gamelist.xml, .nfo, pictures in media folders, and .rmp/.cfg input files, to and from a game's `.wittyplay`.

## Decisions

- XML through `quick-xml` 0.37, read strictly: any parse error, any entity that isn't one of the five standard ones (so a DOCTYPE entity can't expand), or an encoding other than UTF-8 makes the file unreadable, as in the Go. Elements the package doesn't know, and a `<game>`'s attributes, are kept raw and written back. Output text is escaped as Go's encoder escaped it, and indented with tabs.
- Maps the Go iterated in random order (picture roles, remap players) are iterated in sorted order, so results are repeatable.
- The crate opens no file: it works out which names are about a game (`Names`, `Beside`), and turns the bytes of those files into a `.wittyplay` and back.
- A folder's gamelist.xml is split once (`split_gamelist`), and each game keeps its own entry.

## Names

| Go | Rust |
|---|---|
| `MaxGamelist`, `MaxNFO`, `MaxConfig` | `MAX_GAMELIST`, `MAX_NFO`, `MAX_CONFIG` |
| `Found` (`Any`) | `Found` (`any`); `Sources` are `PathBuf`s |
| `BaseOf`, `Base`, `SidecarPath`, `Has` | `Names`, `Beside::of` |
| `Gather(path) (*Doc, Found, error)` | `gather(base, &Beside, entry, &files) -> Result<(Option<Doc>, Found), Error>` |
| `WriteOut(path, doc, console, opt)`, `Written` | `write_out(base, &Doc, console, &Options, old) -> Result<Vec<Part>, String>` and `update_gamelist`; the module writes the parts |
| internals (`readGamelist`, `readNFO`, `readRemap`, `readConfig`, `picturesBeside`, `mergeConfigFile`, `inside`, ...) | same names in snake_case, private |

## Tests

| Go test | Rust test |
|---|---|
| TestGatherAndWriteOut | gather_and_write_out |
| TestNothingBeside | nothing_beside |
| TestHostileFiles | hostile_files |
| TestSeveralPicturesGathered | several_pictures_gathered |
| (new) | helpers |

## Parity rows

| Row | Status | Rust test |
|---|---|---|
| PLAY-559 | full | gather_and_write_out, several_pictures_gathered, hostile_files |
| PLAY-452 (the `writeout` route's file writing) | full, with `api::sidecar` and `beside` of the `wittyplay` crate | gather_and_write_out |

## Gaps

- Test pictures have valid PNG headers but no real pixel data, since the picture checks read headers only.
- A file with an unusual XML prolog (for example a `<?xml-stylesheet?>` before the root) is handled by skipping it; Go did the same.
