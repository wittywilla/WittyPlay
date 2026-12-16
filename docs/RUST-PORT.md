# WittyPlay: the Rust port (0.10.0-alpha)

WittyPlay was Go on module API 6. For 0.10.0-alpha it becomes a Rust module on module API 7. It has every feature
it had, including every layout and view option and the phone layout, and it builds as a standalone desktop app. Its
scope is the 671 `PLAY-` rows in WittyMediaServer's `docs/plans/parity/wittyplay.md` (branch `rust-server-0.10`),
plus the module-side WittyPlay rows of WittyMediaClient's `docs/PARITY.md` (`rust-rebuild`).

Branch: `rust-0.10`, with pull requests into `testing`. The rules for each package's port are in
[port/RULES.md](port/RULES.md), and each crate's own record is `docs/port/<crate>.md`.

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
| `wittyplay-tools` | `cmd/wittyplay-probe`, `cmd/wittyplay-emuschema`, `cmd/wittyplay-check` | 4 |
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
   Only the four crates listed in `Cargo.toml` allow it, and each block carries a SAFETY comment.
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

## Gaps sent to the module SDK (2026-12-16)

1. There's no live socket from a view to the module, and streaming and input need one. The proposal is
   `witty.socket(op)`, which gives a signed wss address proxied by the host.
2. WebRTC media needs UDP on the home network (`network.listen.lan`) and a fixed port range.
3. Running downloaded native code: cores and standalone emulators.
4. `witty app` (the standalone desktop app) is "later" in the SDK. Until it lands, `wittyplay-app` embeds WittyHost
   and the module.
5. Play sessions are missing: startSession, which the server may refuse because of screen time or games being
   turned off; endSession; and the event `session.stopped`. They were sent to module-sdk and rust-server.
6. Audit rows, which the module writes and lists, are missing too.

## Windows handoff

- Clone into `C:\WittyDev\Github\rust-wittyplay\WittyPlay` and check out `rust-0.10`.
- Install a Rust toolchain of 1.95 or later with the MSVC target, and Node 24 for `web/`.
- Run `cargo test --workspace`. The Windows-only code is in `wittyplay-hostsandbox` (job objects, low integrity),
  `wittyplay-appcontrol` (Smart App Control) and `wittyplay-libretro` (`LoadLibrary`), and it builds only on
  Windows. Those tests must be run there.
- Still to check on Windows: a game runs in the sandboxed runner and streams to a browser (the table in README,
  "Windows").

## State

Wave 1 started 2026-12-16.
