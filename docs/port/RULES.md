# Rules for porting a WittyPlay package from Go to Rust

Every helper who ports a package follows these. The plan, the crate map and the decisions are in
[../RUST-PORT.md](../RUST-PORT.md).

## Where

- The Go to port is read from `/Volumes/WittyDev/Github/rust-wittyplay/WittyPlay-go`. It's a read-only copy of
  branch `alpha`, so never change it.
- Write only in your own worktree, `/Volumes/WittyDev/Github/rust-wittyplay/wt/<name>`, on branch
  `rust-0.10-<name>`, and only under the crate folders you were given (`crates/<crate>/`) plus
  `docs/port/<crate>.md`. Never edit the root `Cargo.toml`. If you need a shared dependency, add it to your own
  crate's `Cargo.toml` with a version. A crate is picked up by `members = ["crates/*"]`.
- Build output goes to `CARGO_TARGET_DIR=/Volumes/WittyDev2/cache/wittyplay-shared`, one folder for every
  helper (cargo takes turns on its lock; new clones and worktrees go under /Volumes/WittyDev2/Github). Nothing goes under `~/Documents` or the Mac's internal
  storage, and nothing under `cargo-target` is deleted by a helper. Use Rust 1.96 (`cargo +1.96`).
- Delete the Go files (code and tests, plus Go-only testdata) of each package you port, in your branch. Keep data
  files the Rust code still reads, such as JSON tables and `.txt` lists, moving them into your crate.
- Commit in your branch with clear messages. End each commit with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Don't push, don't merge, don't tag.

## How

- **Parity is the rule.** Everything the Go does, the Rust does: every option, value, limit, default, error word the
  person sees, JSON shape and file format. Read the whole Go package before writing. The look may change; a
  missing behaviour may not. If something truly can't be done, write why in your port doc and tell the lead.
- **Same names where possible**, in Rust style (`ChooseEntry` becomes `choose_entry`). Constants keep their values.
- **Tests.** Every Go test (and every subtest that checks something different) becomes a Rust test, named for it in
  snake_case, with the same inputs and expectations. Fuzz tests become fixed-mutation tests with no engine. Tests
  never use the network, never play sound, and never touch port 9797. They don't depend on real games: use the
  fixtures the Go used, or make tiny synthetic files.
- **Crate shape.** `edition.workspace = true` and the other `*.workspace` keys, plus `[lints] workspace = true`. Every
  public item has a doc comment. Unsafe code is denied. Only the crates named in `Cargo.toml` may
  `#![allow(unsafe_code)]`, and each unsafe block needs a `// SAFETY:` line.
- **Dependencies.** Prefer small, pure-Rust crates that cross-compile to Linux (x64, arm64, armv7, x86), Windows
  (x64, arm64), macOS and FreeBSD. Licences must suit AGPL-3.0-or-later: no non-free code (for example, no unRAR
  source). Use the versions in `[workspace.dependencies]` with `x.workspace = true` when they're listed there.
- **Low-end hardware is a major priority.** Use no busy loops or polling where an event exists. Idle work should be
  about zero. Keep memory bounded (caps on caches and reads, as the Go has them). Use no thread per item. Async code
  uses tokio. A library that needs no async stays sync.
- **Before you finish**, these must all pass with no warnings: `cargo fmt --all`, then
  `cargo clippy -p <each crate> --all-targets -- -D warnings`, then `cargo test -p <each crate>`.

## What you hand back

1. `docs/port/<crate>.md` holds:
   - a table that maps the Go names to the Rust names;
   - a table that maps each Go test to its Rust test;
   - a table of the parity rows for your Go files. Find them with
     `grep '<go path>' /Volumes/WittyDev/Github/rust-wittyplay/WittyMediaServer/docs/plans/parity/wittyplay.md`.
     Each row is `| PLAY-nnn | full / partly: what's missing / elsewhere: which crate | Rust test(s) |`;
   - the gaps.
2. A short final report: what was ported, the test count, anything left undone and why, and any public API another
   crate will need to know about.

## Never

- Name copyrighted media, games, brands or competitors in comments, docs or commit messages. Data tables the Go
  already has, such as console and emulator ids and names, are ported as they are.
- Weaken a sandbox, a limit or a security check to make a test pass.

## Porting a group of routes (`api/`, `rpc/`, `ui/` into the crate `wittyplay`)

The module crate is `crates/wittyplay`. Read `src/web.rs`, `src/app.rs`, `src/settings.rs`, `src/testhost.rs` and the
example group `src/api/gaming.rs` first.

- **One file per group**: `src/api/<group>.rs` with `pub fn routes() -> Router<Arc<App>>`, merged in `api::router`
  (one `.merge(<group>::routes())` line). Paths and methods are `api.json`'s; a rest parameter `{rest...}` is
  axum's `{*rest}`.
- **Every route is a `do_*` function** taking `&App`, `&HostClient` and `&Who` (plus what the call carries) and
  answering [`Done`](crates/wittyplay/src/web.rs) or a response. The axum handler only unpacks the call
  (`Who::of(&cx)?`, `cx.host()`). Errors are `Fail`, with the Go message word for word and the Go status.
- **Take each route you port off `api::PENDING`.** The test `every_operation_has_a_route` checks the list is
  exact. A socket (`x-witty-socket`) is registered in `main.rs` with `Module::socket` and listed in
  `api::SOCKETS`.
- **The host.** Use the SDK's `HostClient` calls (sessions, audit, items, settings, secrets, native verify,
  store, notify, sockets). Go's `a.Host.Do(...)` calls to old API 6 paths have an API 7 call; where none fits, write
  it as a gap, don't invent a path.
- **Settings** an administrator sets are in `settings.json` and read through `app.settings` (Go's `configText`
  becomes `app.settings.text(host, key, def)`). The `wittyplay_config` table (`app.config`/`app.set_config`) is
  only for values the module keeps for itself.
- **Tables.** A Go migration goes into `src/schema.rs` with **its Go version number** and SQL unchanged, so a
  database the Go module left behind opens as it is.
- **State** a group keeps (managers, caches) is a field on `App`; add it in `app.rs`.
- **Tests.** Go handler tests become tests of the `do_*` functions. A test that needs the server writes a small
  `impl HostApi for Mine { type Ctx = (); ... }` answering only what it needs, and calls `testhost::serve(Mine)`
  for a real `HostClient`.
- Don't touch another group's file. If two groups share a Go helper, put it in a new `src/<topic>.rs`.
