# Working on WittyPlay

WittyPlay is a WittyMediaServer module (module API 7), written in Rust, with its pages in TypeScript. This page says
how the code is laid out, how to build and test it, and why it is the way it is.

## Build and test

You need Rust 1.100 or later, Node 26 or later and a C compiler (for zstd and the TLS library).

```text
npm ci
npm run build                   the pages, into web/dist
cargo build -p wittyplay-archive --bins
cargo test --workspace
npm test                        the pages' own logic
npm run browser                 every page used in headless Chrome, without sound
witty check --strict            the manifests, contract and screens
```

- `npm run build` also puts three cores' support files in `bundled/`. Their publisher rebuilds them under the same name, so
  the ones `builds.json` pins may be gone from the net: `WITTYPLAY_SUPPORT_DIR=<folder>` takes them from a folder.
- It also fetches the starter games (`starter.json`) into `bundled/`. With `WITTYPLAY_STARTER_CORE=1`, or in CI, it builds
  their core from source (a C++ compiler; clang on Windows) and writes that file's hash into `native.json`, which the
  module is then built with. `packaging/build.sh` does this and puts `native.json` back; by hand, don't commit the change.
- `tests/snapshots` in `wittyplay-core` holds the tables whose exact answers matter (buttons, core options, settings).
  After a change that is meant, run `WITTYPLAY_BLESS=1 cargo test -p wittyplay-core --test snapshots` and read the diff.
- Tests that need a real graphics card, core or games folder are ignored unless their variables are set
  (`WITTYPLAY_TEST_GPU_CORE`, `WITTYPLAY_TEST_GPU_ROM`, `WITTYPLAY_GAMES_FOLDER`).
- Windows-only code is in `wittyplay-hostsandbox`, `wittyplay-appcontrol` and `wittyplay-libretro`, and is built and
  tested only on Windows.

## The desktop app

`crates/wittyplay-app` plays games on a computer with no server. The SDK's app host runs this very module beside it, its
pages are drawn by the SDK's renderer, and the app adds the start page and a player of its own, which speaks the stream
of [CLIENTS.md](CLIENTS.md). Run it with a packed module: `WITTYPLAY_MODULE=<folder> cargo run` in its folder.
`packaging/build.sh <folder>` builds it with all it needs beside it, and `packaging/macos`, `packaging/linux` and
`packaging/windows` make the packages.

With `--features testcore` the app has the module's test core and its made-up console, whose games are any files that end
in `.wittytest`. A package never has it. `src/window/look.rs` plays such a game with no window and keeps pictures of
every screen.

## Browser tests

`web/browser/*.test.mjs` opens the views in headless Chrome or Chromium (`CHROME` names another one), muted, in a
sandboxed frame under a view's content rules, and uses each page as a person would: what is shown, and which route is
called with what body. `web/browser/driver.mjs` is what the tests use and `web/browser/host.mjs` the made-up host. A
fixture's answer and a view's request body are checked against `api.json`; a console error or a blocked request fails
the test. Each file has its own browser, profile and port, so files run at the same time. Set `SHOTS` to a folder to get
a picture of the page from each failing test.

The made-up host keeps `witty.storage` for each person and sends pictures with no `Access-Control-Allow-Origin`, as
real hosts do.

A view's frame cannot keep anything, download a file or open a link, so the pages ask the host: what a person chooses
is kept by `witty.storage` (`web/app/host/ui/userPrefs.ts`), files are saved by `witty.save`
(`web/app/host/download.ts`) and links open with `witty.open`. A route's query holds one value a key, so controller
profiles are exported one request each, and put together.

## The crates

| Crate | What it does |
|---|---|
| `wittyplay` | The module's program: routes, sockets, page sources and commands, the metadata worker |
| `wittyplay-core` | Consoles, settings, controls, profiles, what each core needs |
| `wittyplay-store` | The database |
| `wittyplay-scan`, `wittyplay-gameid` | Which files are games, for which console, and which are one game |
| `wittyplay-meta` | Metadata sources, matching, logos |
| `wittyplay-file`, `wittyplay-gamefiles` | `.wittyplay` files, and the standard files kept beside games |
| `wittyplay-archive` | Lists and unpacks archives, in a worker process of their own |
| `wittyplay-patch`, `wittyplay-langtag` | IPS and BPS patches; language codes |
| `wittyplay-cores` | Installs and checks libretro cores, custom ones too |
| `wittyplay-libretro`, `wittyplay-runner`, `wittyplay-ipc` | Runs a core in a sandboxed process, and the protocol to it |
| `wittyplay-app` | The desktop app, a workspace of its own: see above |
| `wittyplay-hostsandbox`, `wittyplay-appcontrol` | The runner's sandbox; Windows Smart App Control |
| `wittyplay-engine`, `wittyplay-stream` | Game sessions, encoders, WebRTC and WebSocket viewers |
| `wittyplay-emulators`, `wittyplay-docker`, `wittyplay-local`, `wittyplay-inputagent` | Standalone emulators, in a container or beside the server |
| `wittyplay-check`, `wittyplay-probe`, `wittyplay-emuschema` | Developer tools: play games headlessly, measure streaming, write settings schemas |
| `wittyplay-fakecore` | A tiny core for tests; not released |

`web/app` holds the pages, built as views that talk to the module over the SDK's bridge. `screens.json` holds the
pages every app draws by itself.

## Rules the code keeps

- **A route** is declared in `api.json`, and its handler is a `do_*` function that takes the app, the host and who is
  asking, so tests call it without a server. A test holds the router to `api.json`.
- **The database** is made by the steps in `schema.rs`. A released step is never edited; a change is a new step.
- **Paths** use `/` inside the scan and the store, and the system's own form wherever a person or the host sees them.
- **Unsafe code** is denied for the workspace. The few crates that call a core, a graphics driver or the system's
  sandbox allow it for themselves, and every block says why it is sound.
- **Cores put there by hand:** a core's download in `cores/downloaded/` of the module's data folder, under the name it has at the
  source (`fceumm_libretro.so.zip`), is used instead of the network. It has to be the build `native.json` lists.
- **Native code** (cores and emulators) is downloaded only from the pinned list in `native.json`, checked by hash, and
  runs only in the sandboxed runner. `scripts/pin-native.mjs` writes the list when a release is made.
- **The games index** (`gameindex.rs`) keeps one compact row per game, shared by everyone. Who may see a game is asked
  of the server when a list is answered.
- **Idle costs nothing.** Work starts from an event or a request; there are no polling loops.
- **Fixtures** use made-up games and names.
