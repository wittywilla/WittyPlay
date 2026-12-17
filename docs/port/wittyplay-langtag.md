# wittyplay-langtag

Port of Go `langtag/`. Same table (203 entries), same rules. Keep it in step with the server's `pkg/langtag`.

## Names

| Go | Rust |
|---|---|
| `Canonical(tag) (string, bool)` | `canonical(&str) -> Option<String>` |
| `Valid`, `Base`, `Known`, `Name`, `Same` | `valid`, `base`, `known`, `name`, `same` |
| `Best(want, have []string) string` | `best(&str, &[String]) -> String` |
| `All() []string` | `all() -> Vec<String>` |
| `table` / `lang` | `TABLE` / `Lang` (public) |

## Tests

| Go test | Rust test |
|---|---|
| TestCanonical | canonical_forms |
| TestEveryISO6391LanguageIsKnown | every_iso6391_language_is_known |
| TestSameAndBest | same_and_best |

## Parity rows

No `PLAY-` row names this package directly; it is used by the file format's language handling (PLAY-558).

## Gaps

None.
