# WittyPlay: the Rust port (0.10.0-alpha)

WittyPlay was Go on module API 6. For 0.10.0-alpha it becomes a Rust module on module API 7. It has every feature
it had, including every layout and view option and the phone layout, and it builds as a standalone desktop app. Its
scope is the 671 `PLAY-` rows in WittyMediaServer's `docs/plans/parity/wittyplay.md` (branch `rust-server-0.10`),
plus the module-side WittyPlay rows of WittyMediaClient's `docs/PARITY.md` (`rust-rebuild`).

Branch: `rust-0.10`, with pull requests into `testing`. The rules for each package's port are in
[port/RULES.md](port/RULES.md), and each crate's own record is `docs/port/<crate>.md`.

## Resume here (2026-12-17)

- **Open PR:** wittywilla/WittyPlay#202 (draft), `rust-0.10` into `testing`.
- **Merged into `rust-0.10`:** every library crate (all Go packages but `api/`, `rpc/`, `ui/` and `cmd/`), and the
  start of the module crate `crates/wittyplay`: app state, errors, settings from the server, the test host, and
  `api::PENDING`, the list of `api.json` operations without a route (181 of 182 left at its start). The pattern for
  a route group is the last section of `docs/port/RULES.md`.
- **Stopped by the weekly usage limit (resets 2026-12-23, 9am):** both route-group helpers. Each branch's last
  commit is "WIP (...)", their unfinished work, which may not build. To go on: resume each helper (SendMessage to
  it, as its transcript is kept) or start a new one on the same worktree (`wt/play`, `wt/consoles`), first making
  the WIP commit build, then finishing the group.
- **In flight, each on its own pushed branch:**
  - `rust-0.10-play`: play, seats, sessions, rooms, invites, online, saves, emulators, Docker routes and the two
    sockets;
  - `rust-0.10-consoles`: consoles, cores, BIOS, custom consoles, GPU, performance and the gaming settings.

  Merge each into `rust-0.10`; on a conflict, take `--theirs` for `Cargo.lock` and keep both sides of
  `api/mod.rs`, `app.rs`, `schema.rs` and `main.rs`. Build `cargo +1.96 build -p wittyplay-archive --bins` first,
  then run `cargo +1.96 test --workspace` on the Mac and on `ssh windows-pc` (`D:\WittyDev\Github\WittyPlay`).
- **Next 3:**
  1. The library and metadata routes: game details and their worker, metadata sources, logos, pictures, console
     photos, refresh, scan routes and hooks, review and decide, the WittyPlay file edits (`wittyplay_*.go`).
  2. The settings and page routes: profiles, controls, options, background, bezels, cheats, patches,
     achievements, home, setup, and the SDUI sources with `ui/` and the rest of `rpc/`.
  3. The tools (`emuschema`, `check`; `wittyplay-probe` is done, see [port/wittyplay-probe.md](port/wittyplay-probe.md)), `wittyplay-app`, and the views taking up the bridge
     items now in the SDK (dcf5cd0).
- **Then (done on `rust-0.10-nogo`):** delete `module.json`, `integration.json`, `sdui.json`, `facade.json` and `go.mod`, so no `.go` file is
  left. Run `witty check --strict` and `witty test`. Make one PR on WittyMediaServer `rust-server-0.10` with the
  PLAY- rows (status and Rust test cells only, from `docs/port/*.md`), and correct the three wrong row texts listed
  under "Follow-ups".

## Crates

| Crate | From Go | Wave |
|---|---|---|
| `wittyplay-engine` | `engine` | 1 |
| `wittyplay-ipc` | `ipc` | 1 |
| `wittyplay-core` | the root package (consoles, settings, controls, profiles, custom consoles, traits, BIOS, cheats, layouts) | 1 |
| `wittyplay-patch` | `patch` (IPS, BPS) | 1 |
| `wittyplay-langtag` | `langtag` | 1 |
| `wittyplay-file` | `wittyplayfile` | 1 |
| `wittyplay-gamefiles` | `gamefiles` | 1 |
| `wittyplay-gameid` | `gameid`, `gameid/fixture` | 1 |
| `wittyplay-store` | `store` | 1 |
| `wittyplay-hostsandbox` | `hostsandbox`, `sandbox/lowlabel` | 1 |
| `wittyplay-appcontrol` | `appcontrol` | 1 |
| `wittyplay-emulators` | `emulators`, `emulators/configfile` (`inputmap` in wave 2) | 1 |
| `wittyplay-archive` | `gamearchive` | 2 |
| `wittyplay-inputagent` | `sandbox/docker/inputagent`, `cmd/wittyplay-input-agent` | 2 |
| `wittyplay-libretro` | `libretro` | 2 |
| `wittyplay-cores` | `cores`, `testcore/fakecore` | 2 |
| `wittyplay-runner` | `host`, `testcore`, `cmd/wittyplay-game-runner` | 2 |
| `wittyplay-stream` | `stream` | 2 |
| `wittyplay-meta` | `gamemeta`, `gamelogos` | 3 |
| `wittyplay-scan` | `gamescan` | 3 |
| `wittyplay-docker` | `sandbox/docker`, `sandbox/docker/engine`, `sandbox/local` | 3 |
| `wittyplay-sandbox` | `sandbox/host` (standalone emulators on the server's own desktop) | 3 |
| `wittyplay` | `api`, `rpc`, `ui`, `cmd/wittyplay-module`, the module's program | 4 |
| `wittyplay-probe` | `cmd/wittyplay-probe` (done) | 4 |
| `wittyplay-probe`, `wittyplay-emuschema`, `wittyplay-check` | `cmd/wittyplay-probe`, `cmd/wittyplay-emuschema`, `cmd/wittyplay-check` | 4 |
| `wittyplay-app` | new: the standalone desktop app | 4 |

The web player and pages (`web/`, TypeScript) stay TypeScript. They become module API 7 views that talk over the
view bridge, as WittyPhotos did, and `sdui.json` becomes `screens.json`. The manifest becomes `witty.json`,
`api.json` and `settings.json`.

## Decisions

Each decision was made without waiting, as the owner asked, and is recorded here with its reason.

1. **One Cargo workspace, a crate per Go package group.** The waves follow the Go import graph, so helpers can port
   crates in parallel without waiting on each other.
2. **Unsafe code is `deny`, not `forbid`.** Calling a libretro core (dlopen, C callbacks, GL and Vulkan) and the
   system's sandbox calls (seccomp, rlimits, Windows job objects and integrity levels) can't be done without it.
   Only the crates listed in `Cargo.toml` allow it (`wittyplay-libretro`, `wittyplay-sandbox`, `wittyplay-hostsandbox`, `wittyplay-appcontrol`, and the `wittyplay-inputagent` binary, for one `remove_var` at the start of `main`), and each block carries a SAFETY comment.
3. **The web UI stays TypeScript, as views**, which is the WittyPhotos pattern. API 7 views are static web apps. The
   "no Go" rule doesn't cover TypeScript. Rewriting the 22k-line player in another language would add risk and no
   feature.
4. **The Go stays readable** in a read-only copy (`WittyPlay-go`, branch `alpha`) while each package is deleted from
   `rust-0.10` as it's ported. Progress then shows as Go files gone.
5. **Each crate keeps its parity rows in `docs/port/<crate>.md`.** They're folded into WittyMediaServer's
   `parity/wittyplay.md` by the lead, so that one file isn't edited by many hands.
6. **Libretro cores are native code that an admin downloads.** They're kept to the hash allow-list the Go already
   pins (`corebuilds.txt`), loaded only in the sandboxed runner process, and declared as a capability. This has been
   asked of the module SDK; see Gaps.
7. **The games library is listed whole and sorted in the module.** The Host API's `listItems` has no sort, rating,
   genre, series or console filter, as the API 6 host query had. The module reads a library page by page, caches it
   per person for a short time, and sorts and filters it itself, as WittyPhotos does. A games library is small
   enough for this, and the Host API stays small.
8. **Paths inside a crate use `/`; paths that leave it are native.** Go's `filepath` splits on `\` as well as `/`
   on Windows and gives `\` back. The Rust helpers (`wittyplay-scan`'s `gopath`) take either on the way in
   (`gopath::inner`), keep and store `/`, and give native paths back (`gopath::native`) in every path the host or a
   person gets. Without this, a scan found nothing on Windows. The module crate does the same at its routes.

## Gaps sent to the module SDK (2026-12-16), and the answers

All six were accepted by the module SDK session on 2026-12-16:

1. **Live socket from a view.** A route with `x-witty-socket: true` (GET) is reached through the bridge's
   `witty.socket(op, {path, query})`, which gives a WebSocket at a signed address valid for 60 s. The module side
   handles it with `Module::socket`. Limits: 1 MB a message, 64 sockets, and an idle close after 30 s. The work is
   on branch `sdk/sockets`. Streaming over WebSocket, input and WebRTC signalling all use it.
2. **UDP for WebRTC.** `network.listen.lan` plus `network.ports: [{protocol: udp, from, to, why}]`. The ports really
   granted are read from `grants.ports`.
3. **Native code.** `native.json` in the signed package lists each core and emulator build
   (`{name, sha256, os, arch, kind, size}`) under the capability `native.run`. The module downloads a build into its
   data folder and calls `POST /v1/native/verify {file}`. The host checks it and moves it into `WITTY_NATIVE`, the
   only folder that may run code. `corebuilds.txt` becomes `native.json`. Standalone emulators are kind `program`.
4. **`witty app`.** Nobody is building it, so `wittyplay-app` stays an interim, thin main: WittyHost, the module and
   the player. It folds into `witty app` (S6) later.
5. **Sessions** (capability `sessions`): `POST /v1/sessions {kind, item?, title, person}` answers `{session}`, or 403
   with a reason. Also `DELETE /v1/sessions/{id}`, `PATCH /v1/sessions/{id} {position?, state}`, and the event
   `session.stopped {session, reason}`. The work is on branch `sdk/host-tv`.
6. **Audit** (capability `audit`): `POST /v1/audit {action, target?, detail?, person?}` and `GET /v1/audit`.

A second round of seven gaps was answered on 2026-12-16. All but one are being built on `sdk/sockets`:

- **Uploads:** `application/octet-stream` bodies (up to 4 GB, one file per call), and the bridge's `call` takes a
  Blob or ArrayBuffer.
- **The player's fullscreen frame:** set as `frame: "fullscreen"` on its screens page, not as a field of the view.
- **Settings menu placement:** `settingsPage {after, keywords, notes}`.
- **Setup steps:** these gain `after`, `version` and `later`.
- **Log topics:** these carry a label and a description.
- **Scan extensions:** the limit rises to 256.
- **A custom core from a URL:** an admin's server setting with `format: uri` and `x-witty-egress: true`, in place of
  `network: any`.
- **Core hashes:** pinned at release by `scripts/pin-native.mjs`, which downloads each build and hashes it. The
  host never trusts a hash fetched at run time.

Also from the SDK:
- Screens hooks for games: detail pages `{"kind": "detail", "match": {"mediaKind": "game"}}`,
  `cardStyles {"games": "case"}`, and `folds: ["games"]` on a nav entry.
- Libraries the module holds come with `createLibrary` and `putLibraryItems` (`sdk/host-tv`).
- Memory: keep one compact index per library, not one per person, and check access when answering (the WittyPhotos
  pattern is `a_big_library_fits_the_memory_budget`).

## Windows handoff

- The Windows PC (`ssh windows-pc`) has a clone at `D:\WittyDev\Github\rust-wittyplay\WittyPlay` (branch `rust-0.10`).
  Its build output goes in `D:\WittyDev\cache\cargo-target\wittyplay`. In cmd, write `set "CARGO_TARGET_DIR=..."` with the quotes,
  or a trailing space ends up in the path.
- Install a Rust toolchain of 1.95 or later with the MSVC target, and Node 24 for `web/`.
- Run `cargo test --workspace`. The Windows-only code is in `wittyplay-hostsandbox` (job objects, low integrity),
  `wittyplay-appcontrol` (Smart App Control) and `wittyplay-libretro` (`LoadLibrary`), and it builds only on
  Windows. Those tests must be run there.
- Run on real Windows 2026-12-16: `wittyplay-hostsandbox` (4 tests, including both low-integrity label tests and
  the check that printing can't reach the protocol pipe) and `wittyplay-appcontrol` (9 tests, including the Smart
  App Control state and the signature checks). All pass.
- On 2026-12-16 the owner's checkout `D:\WittyDev\Github\WittyPlay` was switched to `rust-0.10`, and
  `cargo test --workspace` passes there for every merged crate. The one failure was a test that compared paths as
  text (`gameid` sheets), and it was fixed.
- On 2026-12-17 the whole workspace (sandbox, gameid, store, formats, foundation, emulators) passes on Windows. A
  test recorded on macOS expected Dolphin's fast memory off; the Go turns it on for Windows and Linux, and the test
  now expects that.
- On 2026-12-17 `wittyplay-libretro` passed on the Windows PC with its real graphics card (an RTX 3070 laptop
  card): GL by WGL (a hardware frame, and one as NV12) and Vulkan (read-back and NV12) ran for real. The test that
  runs a real GPU core waits on `WITTYPLAY_TEST_GPU_CORE` and `WITTYPLAY_TEST_GPU_ROM`. On macOS, GL by CGL ran on
  the M3 Pro. Linux (EGL, exec-stack, memfd) still runs first in CI.
- On 2026-12-17 the whole workspace passed on Windows again after the runner, archives and parity fixes merged. That
  includes the archive worker's job object. The archive cache tests take turns: the unpack workers run at
  below-normal priority, as in the Go, and starve when 18 tests start them at once on a busy machine.
- The archive crate's zstd (for 7z) is C, so cross builds for arm64, armv7 and FreeBSD need a C cross compiler.
  Native builds need nothing extra.
- Helpers run at most two at a time, so the usage limit lasts its window.
- Still to check on Windows: a game runs in the sandboxed runner and streams to a browser (the table in README,
  "Windows").

## State

Wave 1 started 2026-12-16.

## Follow-ups found while merging

- `wittyplay-emulators` `configfile` refuses an emulator settings file that isn't UTF-8. The Go kept its bytes as they
  were. That falls short of parity, so it must keep the bytes it doesn't change, as the Go did.
- Three rows of the inventory say something the Go doesn't do: the hotkey rows' "33 names" (there are 16), the Wii row
  leaving out buttons 1 and 2, and PLAY-505 (only the N64 moves the D-pad to T/G/F/H). The tests follow the Go. The
  row texts get corrected in the parity PR.
- **The module serves the games library's own routes.** The Go pages called server routes for the library (its
  libraries, list, detail, edit, scan, artwork, who played, secret keys, brand logos). Under API 7 the module serves
  these itself over the Host API, as WittyPhotos does. Wave 4 adds them to `api.json`: `listGameLibraries`,
  `getGamesLibraryScan`, `startGamesLibraryScan`, `listGames`, `getGame`, `putGame`, `listGameArtwork`,
  `listGameUsers`, `putGameSecret`, and the brand-logo routes. `web/app/operations.ts` already calls them.
- `api.json` also needs these changes from the web port:
  - `me` accepted in `/play/{sid}/seats/{user}`;
  - comma lists of `id` for `/game-profiles/export`;
  - the other core to try (`alternative`) when an install fails, carried in the problem;
  - upload options in the query, with a password replaced by a ticket from a first call.
- Bridge gaps sent to the module SDK on 2026-12-17: binary answers and `blob:` pictures, `save` of binary files,
  device-local storage, navigate with params and `on('back')`, play on another device, and `hello.person.id`.
- `web/witty.js` is the SDK bridge with a `socket` request patched in. It's replaced by the SDK's file once
  `sdk/sockets` lands.
- The module SDK accepted all six bridge gaps (2026-12-17). They're being built on `sdk/sockets`. Once that lands,
  the views take them up in a web follow-up:
  - `witty.media(op, {path, query})` gives `{url}` for pictures from the module's own routes, and `call` answers an
    ArrayBuffer for binary routes. Views may show `blob:` pictures and sound.
  - `witty.save({name, type, data})` saves binary files up to 64 MB.
  - `witty.storage.get/set/remove/keys` keeps choices on the device, per person, module and view, up to 64 KB. It
    holds touch on/off, the device's name and view modes.
  - `witty.navigate({view, params})` opens a view with options, and `witty.on('back', fn)` lets the player keep
    Back for the game menu.
  - `witty.cast({item, view, params})` plays on another device.
  - `hello.person.id` gives the person's id, which seats and invites use (so no `me` in seat routes).
  - The standalone emulator's desktop (VNC) comes over `witty.socket`.
- `sdk/host-tv` was pushed at WittyModule 0806de6 (2026-12-17) and merges into `sdk/witty-0.10` next:
  - `startSession`, `changeSession` and `endSession`, with the event `session.stopped`, whose reasons are
    screen-time, kind-off, signed-out and server (WM4012 to WM4014);
  - `addAudit` and `listAudit`;
  - raw `application/octet-stream` bodies.

  The shapes are in the shared notes' module-port-guide.md. The module crate (wave 4) uses them.
- On 2026-12-17 the SDK became one branch, `sdk/witty-0.10`, and the `witty` crate is pinned to bc41817; later the same
  day to a514288, which has sockets (view to module), media addresses and the player's stream, binary bodies, setup
  steps and settingsPages; then to dcf5cd0, which adds the six bridge items (binary `call` answers, `witty.save`
  with binary data up to 64 MB, `witty.storage`, `witty.navigate({view|page, params})` with `on('back')`,
  `witty.cast`, `hello.person {id, name, profile?, admin}`; shapes in the SDK's docs/VIEWS.md) and needs Rust 1.96,
  so the workspace's `rust-version` is 1.96. CI is the SDK's reusable `module-ci.yml` (Rust 1.96 on Linux, macOS
  and Windows; fmt, clippy, tests, web tests, `witty check --strict`, `witty test`), and release is its
  `module-release.yml`.
  - That commit has sessions, audit, held libraries, raw bodies, x-witty-process and SDUI.
  - `sdk/sockets` (WebSockets, ports, native by hash, media, binary bodies, setup steps, settingsPages) merges next.
  - The six bridge items for the views come after that.
- On 2026-12-18 the pin moved to 3c0665c (SDUI phase 1): routes are served under `/api/v2/modules/wittyplay`
  (`ROUTE_BASE`), `web::Json` and `web::Query` are the SDK's own and refuse a request they can't read with a Problem,
  the SDK installs no `tracing` subscriber (`stderr_log.rs` writes the JSON lines the host reads), and a page command is
  `wittyplay:<name>`, answered by `Module::command` with an Answer (see [port/manifest.md](port/manifest.md), item 14).
- Streaming merged on 2026-12-17. It passes on macOS and Windows (94 tests), with WebRTC on str0m and nothing left
  that needed webrtc-rs. Its gaps, given to the `streamfix` helper:
  - The runner's sandbox at start is missing. On Windows that's the job object, the low-integrity token and the
    priority raise; on Linux, `PR_SET_PDEATHSIG` and ambient capabilities. It belongs in `wittyplay-hostsandbox`,
    which may use unsafe. The group kill shells out to `kill` or `taskkill` today.
  - There's no in-process WebRTC loopback test, so the end-to-end test, the relay tests and the test that offers
    which never connect are let go are all unported.
  - About 30 Go tests aren't ported: crash, runner faults, timing end to end, docker, kill, loopback, fork, the
    Linux runner and the Darwin and Windows sandbox. Many need a fake runner program.
  - `str0m`'s crypto brings `aws-lc-sys` (C), so cross builds need a C compiler. Native Windows builds it.
