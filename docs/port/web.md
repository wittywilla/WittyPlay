# The web pages: API 6 bundle to API 7 views

The pages (`web/`) were a bundle that ran inside the server's web app with the person's session (`register.tsx`, imports of the server's own parts). They are now the eight views of `witty.json` (`player`, `games`, `controllers`, `couch`, `store`, `metadata`, `preferences`, `setup`), each a static app in `web/dist/<view>/` built by `npm run build` (`scripts/build.mjs`, esbuild, one script and one stylesheet each). A view holds no token and talks only over the view bridge (`web/witty.js`, the SDK's `bridge.js` plus a `socket` request until sdk/sockets lands).

Notes of each part: [web-kit.md](web-kit.md) (the local UI kit `web/app/host/`), [web-player.md](web-player.md) (player, controllers, tests), [web-settings.md](web-settings.md) (store, metadata, preferences, setup).

## What replaced what

| API 6 | API 7 |
|---|---|
| `fetch`/`api.get('/modules/wittyplay/...')` | `api.get(oldPath)` in `web/app/api.ts` finds the operationId in `web/app/operations.ts` (generated from `api.json` by `npm run ops`, checked by `scripts/test-web.mjs`) and calls `witty.call(operationId, {path, query, body})` |
| WebSockets (stream, input, desktop) | `socket('openPlayStreamSocket' / 'kasmSocket', {path})` in `web/app/bridge.ts` -> `witty.socket` (the copy of the bridge has a `socket` request answering {url}; the SDK's `bridge.js` does not yet). RTCPeerConnection runs in the view |
| `posterUrl`, `mediaUrl`, picture `src`s | `useItemImage` (`witty.image`), `useBinaryUrl` / `binaryUrl` (a module route answering `{contentType, base64}` or `{url}` -> blob address) in `web/app/pictures.ts` |
| uploads (`XMLHttpRequest`, `sendBytes`) | `upload(method, path, Blob)`: the Blob is the call's `body` (octet-stream routes, one file per call) |
| downloads | text/JSON: `witty.save`; bytes: see gaps |
| `<Link>` to app pages, `window.location` | the view's memory router for its own routes; `witty.navigate({page|view|item|library})`, `witty.play` for the rest (`web/app/shell/Outside.tsx`) |
| `@wms/app/*` (the server's parts) | `web/app/host/*`: a local kit with the same names (`docs/port/web-kit.md`) |
| `register.tsx` routes and settings | `views` (below) |
| SDUI spec pages (`web/app/spec/specs/*`, `web/tests/specs.test.ts`) | removed: plain React (emulator choices, manual emulator, console cores) or `screens.json` pages |

### How `register.tsx` maps

| Old | New |
|---|---|
| route `/wittyplay/*`, `/page/wittyplay*`, `/games`, `/games/library/:id`, `/games/game/:id` | view `games` (routes `/wittyplay/consoles[/:id]`, `/wittyplay/library[/:id]`, `/wittyplay/game/:id[/file]`, `/wittyplay/pictures`, `/games`, `/games/library/:id`, `/games/game/:id`, plus the plain `/library/:id` and `/item/:id` pages of the NativeView); hello params `path`, `item`, `library`, `console`, `game` say where to start |
| route `/game/:id` | view `player` (hello params `item`, `resume`, `slot`, `safe`, `emulator`, `join`, `invite`) |
| route `/controllers`, `/page/wittyplay-controllers` | view `controllers` (param `console`) |
| route `/big/*` | view `couch` |
| settings `gaming`, `games-support`, `emulators` | view `store` (routes `/gaming`, `/games-support`, `/emulators`, `/performance`, `/region-order`, `/console-photos`; param `section`) |
| settings `game-metadata` | view `metadata` |
| settings `games` (+ the Layout, tabs and buttons page of PlaySettings) | view `preferences` |
| setup `games` | view `setup` |
| `cards.game` (MainGames), `PageRoutes`, `PlaySettings` hub | `screens.json` `cardStyles`/`folds` (sdk/host-tv); the host's Settings; deleted |

## Tests

`npm test` builds every view, then runs 58 + 4 + 8 + 22 + 3 + 50 + 17 + 5 + 2 + 2 (web/*.test.mjs, scripts/test-web.mjs, scripts/test-units.mjs: `web/tests/*.test.ts`, 109 tests, and `web/tests/routes.test.ts`, 5 tests) and the `.mjs` tests; every old JS test passes except `specs.test.ts` (its subjects are gone). `npm run browser` (`scripts/browser.mjs`, Chrome, mute-audio, no port 9797) opens all eight views in a sandboxed frame under the content rules of a view with made-up answers and checks: no origin, no network of its own, no inline script, every media element muted, something drawn, no error or blocked request.

## Parity rows

| Row | Status | Test |
|---|---|---|
| PLAY-255, PLAY-256, PLAY-257, PLAY-258, PLAY-259, PLAY-260, PLAY-261, PLAY-262, PLAY-263 | partly: the frame comes from screens.json (`frame: fullscreen` etc.), not the view; the route is a path of the view's memory router or a host navigate | scripts/browser.mjs; web/tests/routes.test.ts; scripts/test-web.mjs |
| PLAY-264, PLAY-265, PLAY-266 | partly: the menus (`extends.menus`) open the views store, metadata, preferences; the pages are the views | scripts/browser.mjs; web/tests/switchrow.test.ts |
| PLAY-267 | partly: view `setup` is the step; closing with {done:true} and navigate({page:'libraries'}) assume what the host knows | scripts/browser.mjs |
| PLAY-268, PLAY-269, PLAY-270 | elsewhere: screens.json (page wittyplay-library, cardStyles, folds; sdk/host-tv); the shelves, cases and details inside are the view `games` | scripts/browser.mjs |
| PLAY-513, PLAY-621, PLAY-620 | full (view `controllers`; params.console) | web/tests/virtualpad.test.ts; scripts/browser.mjs |
| PLAY-560, PLAY-638 | full (in view `preferences`) | scripts/browser.mjs |
| PLAY-611, PLAY-612, PLAY-613, PLAY-614, PLAY-615, PLAY-616, PLAY-622, PLAY-623, PLAY-625 | partly: all in view `games` as routes of its memory router; the games list, the game item and the libraries are PENDING operations (listGames, getGame, listGameLibraries) until api.json has them; not run against a real host | scripts/browser.mjs; web/tests/routes.test.ts |
| PLAY-617, PLAY-618, PLAY-619 | partly: the Settings hub is the host's; its game entries are the views store (gaming, games-support, emulators, performance, region-order, console-photos), metadata, preferences (with Layout, tabs and buttons) and games (/wittyplay/pictures); `module options` are settings.json | scripts/browser.mjs |
| PLAY-624 | full (view `couch`) | scripts/browser.mjs |
| PLAY-626 | partly: view `player` (hello params item, resume, slot, safe, emulator, join, invite); starting it with options needs the host to pass `?` params in navigate({view}) | web/tests/*.test.ts (167 with the .mjs); scripts/browser.mjs |
| PLAY-627, PLAY-628, PLAY-629, PLAY-630, PLAY-632, PLAY-633, PLAY-634 | partly: view `store`; PUT /gaming/settings and the other writes need the operations api.json has (putGamingSettings); art preview pictures need a bytes route | web/tests/emulator.test.ts; web/tests/switchrow.test.ts; scripts/browser.mjs |
| PLAY-631 | partly: uploads go as one Blob per call (octet-stream) with the password, sha256 and name in the query; no upload progress bar (indeterminate) | scripts/browser.mjs |
| PLAY-635 | partly: view `metadata`; the keys are written through PUT /secrets/{name} (pending putGameSecret) until settings.json's x-witty-secret editor takes over | scripts/browser.mjs |
| PLAY-636, PLAY-637, PLAY-639, PLAY-640, PLAY-641, PLAY-642, PLAY-647, PLAY-648, PLAY-650, PLAY-651 | partly: view `games`; the spec pages that drew these in the server (spec/specs/*) are plain React or screens.json now; the data comes through the PENDING operations | scripts/browser.mjs |
| PLAY-643, PLAY-644, PLAY-645, PLAY-646 | full (plain React in the views player and store, same words and fields) | web/tests/emulator.test.ts; scripts/browser.mjs |
| PLAY-649 | full | web/tests/virtualpad.test.ts |
| PLAY-652 | full | web/tests/battery.test.ts |
| PLAY-653 | full | web/tests/latency.test.ts |

## Gaps

1. Operations the pages call that `api.json` lacks (`web/app/api.ts` `PENDING`; the pages send them by these operationIds):
   `listGameLibraries` GET /libraries, `getGamesLibraryScan` GET /libraries/{id}/scan, `startGamesLibraryScan` POST /libraries/{id}/scan, `listGames` GET /items (query: library, kind=game, console, q, sort, desc, limit, offset, players, favourite, series, genre, unmatched ... answers `{items, total}`), `getGame` GET /items/{id}, `putGame` PUT /items/{id}, `listGameArtwork` GET /items/{id}/artwork?kind, `listGameUsers` GET /users, `putGameSecret` PUT /secrets/{name}. Also `/logos/lookup`, `/logos/{id}/image|upload`, DELETE `/logos/{id}` (kit logo chooser; shows names only until they exist).
2. Routes that answer bytes (`getGameBezel`, `getGameSaveThumb`, `getGameBackgroundImage`, `getGameArt`, `getGameSidecarPicture`, `getBrandLogoImage`, `getConsolePhotoImage`, `getPlayScreenshot`, `getGameShot`, achievement badges, art previews) must answer `{contentType, base64}` or `{url}` to a view. Until then their pictures stay empty.
3. Binary downloads (save state, battery, screenshot, clip, pictures file): `witty.save` takes text only, so the buttons stay and do nothing in a frame that can't download; text/JSON files (profiles export, `.wittyplay` file) are saved.
4. Upload routes need the octet-stream requestBody (other branch): background image, save and battery import, bezel, patch, cheats import, `.wittyplay` import, profile import, custom core staging/files. File names and options travel in the query (`name`, `password`, `sha256`, `replaces`); a password in a query should become a ticket from a first call.
5. An emulator's own desktop (`kasmSocket` in an iframe) can't be framed: a view has no server address; the player says so and offers Back.
6. The opaque-origin frame has no `localStorage`: touch on/off, device name, settings level and the view-mode preferences last until the page closes (kit `useUserPref` and `input.ts` fall back to memory).
7. `witty.on('back')` is not wired; Escape, a controller's B and popstate close layers.
8. `navigate({view})` can't carry options: the code sends `navigate({view: 'player?item=12&resume=1'})` (the host should turn what follows `?` into hello params), and the plain Play is `witty.play(item)`. The "Play on another device" remote protocol (`useGameRemote`, `openPlayOn`) has no bridge message: no-ops.
9. `hello.person` has no user id: leaving a seat calls `DELETE /play/{sid}/seats/me` (api.json must accept `me`). `GET /game-profiles/export` is sent with `id=1,2` (one value per query key).
10. Install errors lose `ApiError.data.alternative` (the next core to try); the bridge's problem has no data.
11. Not run against a real host or a real game: the browser check uses made-up answers, and no stream is started.

## What witty.json, api.json and screens.json need

- `api.json`: the operations of gap 1; bytes answers (gap 2); octet-stream bodies and query parameters (gap 4); `me` in `/play/{sid}/seats/{user}`; comma lists for `id` in `/game-profiles/export`; the problem `data` of an install failure.
- `witty.json`: the `socket` bridge request for the `player` view (sdk/sockets); `player` needs `fullscreen` frame in screens.json (already told); permissions unchanged.
- `screens.json`: the page that holds the `player` view with `frame: fullscreen`; NativeViews `wittyplay.games` (hello params `library`, `item`) and `wittyplay.controllers` as in manifest.md; `cardStyles` replace `MainGames`.
