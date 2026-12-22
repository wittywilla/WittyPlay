# The standalone app: wittyplay-app

WittyPlay in a window of its own, so a person can play their games with no WittyMediaServer. This is item 4 of
[RUST-PORT.md](../RUST-PORT.md), "witty app". Nobody builds the SDK's own `witty app` yet, so `wittyplay-app` is an
interim, thin main: it starts WittyHost, the WittyPlay module in it, and the module's own web pages in a window. It
folds into `witty app` later (see "What folds into `witty app`").

## How to run it

```
cargo build -p wittyplay -p wittyplay-app    # the module and the app
npm run build                                # the pages, into web/dist (build time only; no Node at run time)
target/debug/wittyplay-app
```

The first time, the app asks for a games folder, with a chooser that lists this computer's folders. The folders are
kept in `config.json` in the app's data folder; change them any time with the folder button at the top right of the
window (it is hidden while a game is on screen). Closing the window stops the games, the module and the host.

| Option | Meaning |
|---|---|
| `--data <folder>` | The app's own folder (default: `%APPDATA%\WittyPlay`, `~/Library/Application Support/WittyPlay`, or `$XDG_DATA_HOME/wittyplay`). `WITTYPLAY_APP_DATA` does the same. |
| `--module-dir <folder>` | WittyPlay's folder with `witty.json`, `api.json`, `settings.json`, `native.json` and `web/dist`. Default: a `module` folder beside the app, or the nearest folder above the app or the working folder that has WittyPlay's manifest (a checkout). |
| `--module <program>` | The module's program. Default: `wittyplay` beside the app (or one folder up from it). |
| `--no-window` | No window: serve the page on this computer only and print its address. For a machine with no screen, and the tests. |
| `--check` | Start everything, see the host and the module answer, stop, exit. Prints `ok {json} at host:port`. |

Exit codes: 75 when another copy runs, 78 when the module's folder or program can't be found, 69 when the host can't
start, 73 for a lock file problem, 64 for a wrong option, 70 for a window problem.

Linux needs `libwebkit2gtk-4.1` and `libgtk-3` (and their `-dev` packages to build); Windows needs the WebView2 runtime
(on Windows 11 and updated Windows 10); macOS needs nothing. Build with `--no-default-features` to leave the window
(and those libraries) out.

## Design

```
wittyplay-app (one program, one process tree)
 |- tokio runtime
 |   |- Core: WittyHost (witty-host) + the module's program, started by the host's supervisor
 |   |         (on demand, idle stop after 5 minutes, group kill on stop)
 |   `- server: axum on 127.0.0.1, the page and the host side of the view bridge
 `- main thread: tao event loop + wry webview, on the server's address
```

- **Host.** `core::Core` starts `witty_host::WittyHost` from the module's own `witty.json`/`api.json`, with the module's
  program as the `main` process and `keep` = the app's data folder, so the module's data, store and settings stay
  between runs. WittyHost is the SDK's host for making and testing a module; the app doesn't build another. The module
  is started by the first call that needs it, and stopped by the host after 5 idle minutes, so a window with nothing
  happening uses no CPU and holds no module process.
- **Person.** One local owner (`core::owner()`, id 1, admin). There is no sign-in. Every call a view makes is made as
  this person.
- **Folders.** `config.json` keeps the chosen games folders. Folders are checked (they must exist; one inside another
  is dropped), saved, and the host is started again with their games. See `library.rs` and the first ask below: the
  folders become a library through the only seam WittyHost has today.
- **Page.** The window opens `http://127.0.0.1:<port>/?key=<one-time key>`. The key sets a session cookie; a request
  without it, with another `Host` (a site pointing its name here), or a write with another `Origin`, is refused. The
  views run in sandboxed frames with no origin and no token, from `/view/<key>/<name>/`, under the content rules the
  SDK's Studio gives them (own files, ticketed picture, media and socket addresses, nothing else), plus
  `allow-pointer-lock` for games.
- **Bridge.** `shell/shell.js` is the host side of the view bridge (module API 7: hello, call, navigate, play, storage,
  settings, image, socket, media, save, back, theme). `call` goes to `/_app/call`, which asks `WittyHost::request` as the
  owner, so the module's routes, the play socket (`witty.socket` to `/api/socket/{op}` through `accept_socket`) and
  the stream path are the module's own, unchanged. `play` opens the module's player view. `save` writes into the
  person's Downloads folder, never over a file. `cast` answers cancelled. `pickImage` answers null (cancelled). A page
  of WittyMediaServer's own (`navigate({page})`) says it isn't in this app.
- **Look.** The shell's theme tokens are fixed (dark), so the app looks the same on every system. The text font is the
  system's UI font.
- **One copy.** `lock.rs` holds an advisory lock on `running.lock` in the data folder for the life of the program (the
  system lets it go when the program ends however it ends). A second copy exits with 75 and a message.
- **Stopping.** The window closing, Ctrl+C or `kill` (SIGTERM) all lead to `Core::stop`: `WittyHost::stop` asks the
  module to stop and kills its process group, which ends the games it started, then the server stops and the runtime
  shuts down. `--check` and `tests/binary.rs` verify that the module's program isn't left running.

### The window technology

wry and tao (a system webview): all Rust, no Electron, no Node at run time; WebView2, WKWebView and WebKitGTK are
already on the computer, so the app adds no browser (a few MB binary, no 100 MB runtime) and the event loop is
`ControlFlow::Wait`, so an idle window uses no CPU. "Same look on every platform" is kept by the pages themselves
(the views and the shell draw everything; the shell's theme is fixed), not by shipping a browser. The cost is that the
three webviews are three engines; the pages already run in all of them as WittyMediaServer's pages do. A bundled
engine (CEF, or Servo when it is ready) would remove that variance at a cost in size and idle load that the weak-PC rule
doesn't allow.

## Tests

Headless, no window:

| Test | What it shows |
|---|---|
| `tests/app.rs::the_host_starts_with_the_module_and_stops_it` | The host starts with the module in it, says hello, the module answers a route as the owner, `stop` ends the module's program |
| `tests/app.rs::the_chosen_folder_is_kept_and_used` | The first run has no folder; the choice is saved in `config.json`, is the host's library, is used by the next start, and changing it replaces it |
| `tests/app.rs::a_folder_that_is_not_there_is_refused` | A bad choice changes nothing |
| `tests/app.rs::only_the_window_with_the_key_gets_in`, `the_page_chooses_the_folder` | The page's access rules and its folder route |
| `tests/binary.rs::check_answers_and_leaves_nothing_running` | `--check` of the real program; the module's program is gone afterwards |
| `tests/binary.rs::one_copy_runs_at_a_time_and_stops_when_asked` | Second copy refused (75); SIGTERM ends the first cleanly |
| unit tests in `config`, `lock`, `library`, `paths`, `browse`, `server` | Round trip and a broken file, the lock, game finding and limits, finding the module, folder listing, saved names |

## Asks of the SDK (witty-host at 3c0665c)

1. **A library that is a folder on disk** (the one that blocks "play my games" end to end). WittyHost's libraries are
   made up (`made::libraries()`), and `Options::item_files` is the only way to give an item real bytes, which are then
   held whole in memory and served by `readItemFile`. That has three faults for a real app: a games library can't be
   made (the library's kind is the item's kind, so the module's `games` library with `game` items can't be built:
   `item_files(library, kind, ...)` makes a library of kind `game`, which the module's `kind == "games"` filter doesn't
   list), files are read at start and limited (`library.rs`: 64 MB a file, 256 MB in all), and a folder change needs a
   restart. Ask: `Options::folder_library(name, kind, path)` (or `WittyHost::add_folder_library`), with the items found
   by the module's `identify`/`describe` scan hooks as WittyMediaServer does, files served from disk with Range, a
   `library.scan.finished` event on `rescan_library`, and a way to change the folders while the host runs.
2. **The person.** `Options::people(Vec<Person>)` (or one owner), so `listUsers` doesn't list the three made-up people
   (Alex, Sam, Robin) next to the owner, and the owner's name is the host's.
3. **Persisting the view bridge's own state.** The bridge host (`storage.*`, `settings.*`) is rebuilt by every host in
   its own shell (Studio's, this app's). A reusable `witty-host` view shell (the bridge host in Rust plus its page, with
   the content rules and the ticketed routes) would remove `server.rs` and `shell/shell.js` from this crate; Studio
   has the same code in `witty-studio`.
4. **A `witty_manifest::check` that doesn't need the pages built** (the app only wants the manifest and routes).

## What folds into `witty app`

`witty app` is the SDK's own "run a module as a desktop app". When it exists, this crate goes down to:

- the person and the folders (`config.rs`, `library.rs`'s scan: WittyPlay is a games module, so what it asks the host for
  is "my library is these folders"), which become settings of the module the app passes the host;
- the window (`window.rs`), the single-instance lock (`lock.rs`), the data folder rules (`paths.rs`), which become
  `witty app`'s for every module;
- the view bridge host (`server.rs`, `shell/`), which becomes the SDK's, shared with Studio.

What stays WittyPlay's: the choice of `games` as the first view and `player` for `play`, and the folder chooser's words.
