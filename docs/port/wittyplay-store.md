# wittyplay-store

Port of Go `store/` (modernc sqlite) to `rusqlite` (bundled). Same file name (`wittyplay.db`), same `store_meta`
table, same pragmas (WAL, busy timeout 5000 ms, foreign keys on), same migration rules (in order of version, each
in a transaction, `version` kept in `store_meta`).

## Go names to Rust names

| Go | Rust |
|---|---|
| `File` | `FILE` |
| `Migration{Version, SQL}` | `Migration{version: i64, sql: &'static str}` |
| `Register(ms...)` | `register(impl IntoIterator<Item = Migration>)`; call before `Db::open` |
| `DB` (embeds `*sql.DB`, one connection) | `Db`; `Db::lock()` gives the `rusqlite::Connection` behind a mutex |
| `Open(dir)` | `Db::open(&Path) -> Result<Db, Error>`; `Error::NoFolder` words: "store: no folder of its own (the data permission)"; migration errors: "store: migration N: ..." |
| `Version(ctx)`, `Meta`, `SetMeta` | `version()`, `meta(key)` (`""` if absent), `set_meta(key, value)` |

## Tests

| Go | Rust |
|---|---|
| `TestMigrateAndImport` | `tests/store.rs::migrate_and_import` |
| (new) | `a_database_made_by_the_go_version_opens` (opens `tests/data/go-made.db`, made by the Go `store` package with modernc: keeps rows and meta, takes a later migration), `tests/failing.rs::a_failing_migration_names_its_version` |

## Parity rows

| Row | Status | Rust test |
|---|---|---|
| PLAY-282 (data kept by WittyPlay: its own database) | partly: the database is here; "backup saves" is the server/api side (elsewhere: `wittyplay`) | `migrate_and_import`, `a_database_made_by_the_go_version_opens` |

## Gaps

- The Go `DB` handed out `database/sql`; callers now use `lock()` and rusqlite directly. Async callers should do
  their queries on a blocking thread.
- Go registered migrations from package `init`; Rust callers call `register` explicitly before opening.
