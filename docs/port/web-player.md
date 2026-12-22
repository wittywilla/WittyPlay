# The player and the controllers screen as views (module API 7)

Views `player` and `controllers`, and what they share (`web/*.ts(x)`, `web/app/pages/Games.tsx`, `web/app/pages/games/` for emulators, cores and
consoles). Every feature of the old pages is kept: the game menu (resume, save and load with names, quit without saving, fast forward, rewind,
change disc, controllers, touch show/hide, connection), touch controls and the layout editor, the OSD, battery chips, hotkeys, latency, the
watchdog, the controllers screen.

## What changed, by file

| File | Change |
|---|---|
| `web/index.ts` | Deleted: there is no package entry. Importers use the files directly (`../../Player`, `../../settings`, ...). |
| `web/app/views/player.tsx` | New. `boot('/')`; reads the hello params with `startOf` and draws `GamePage`. Params: `item` (needed), `resume`, `slot`, `safe`, `emulator`, `join`, `invite`. Without `item` it says there is no game. |
| `web/app/views/controllers.tsx` | New. `boot('/controllers')`; `params.console` opens one console. |
| `web/app/pages/Games.tsx` | `GamePage({ start })` takes what opened the view instead of the address. All calls through `api`/`upload`; the stream through `socket('openPlayStreamSocket', { path: { sid } })`; the cover from `useItemImage`; closing goes to the game's page with `navigate({ item })`; the administrator's way to install a core is `navigate({ view: 'store' })`; starting again (new core, safe mode, a lost seat) remounts the player (no page reload). `ControllersScreen({ initial })`; its Back is `witty.close()`. The profile import is a text body (`upload`), the background upload a File. |
| `web/Player.tsx`, `web/transport.ts` | `PlayHost.streamUrl(sid): string` is `openStream(sid): Promise<WebSocket>`; the transport's `Signal.streamUrl` is `openSocket(): Promise<WebSocket>` (an already open socket is handled). WebRTC stays in the view. | A screenshot is kept in the game's memories by the server (`keepPlayScreenshot`), as a frame cannot download one.
| `web/settings.ts` | `SettingsHost`: no `mediaUrl`; `upload(method, path, body)`. `downloadBlob` is async: a text or JSON file goes to `witty.save`; bytes go as a link with a download name (see gaps). `downloadRoute(path, name)` for routes that answer bytes. |
| `web/Panels.tsx`, `web/Screen.tsx`, `web/Studio.tsx` | Bezel pictures (`BezelImage`, exported), save thumbnails (`SlotThumb`, asked again when `updatedAt` changes) and the controller background (`useBinaryUrl`) are asked for, not linked. Save state download is a button (`downloadRoute`). Profile export goes to `witty.save`. `ProfileHost.backgroundUrl` is gone. |
| `web/EmulatorPlayer.tsx`, `web/emulator.ts`, `pages/games/emulatorsApi.ts`, `EmulatorPlay.tsx` | No `mediaUrl` for an emulator's own desktop (see gaps). `ApiError.code` replaces `data.code`. The "bundle from before standalone emulators" fallback is deleted. |
| `web/input.ts` | `load`/`save` keep the choice in memory when the frame has no storage. |
| `pages/games/consoles.tsx` | `useSettingsHost` without `mediaUrl`, `upload` by method. |
| `pages/games/EmulatorChoices.tsx`, `ManualEmulator.tsx`, `ConsoleCores.tsx` | The SDUI spec pages are plain React (`choices.css`). Same words, rows, links and fields. `EmulatorChoices` starts a game with `shell/openPlayer.ts`. |
| `web/app/shell/playPaths.ts` | Adds `PlayStart`, `startOf(params)` and `startQuery(start)`. The rest (the old Online frame's paths) is used by other files and stays. |
| `web/app/shell/openPlayer.ts` | New: `witty.play(item)` for a plain start; with options it navigates to view `player` (see api needs). |
| `web/app/spec/specs/*`, `web/tests/specs.test.ts` | Deleted (the pages are `screens.json` pages). |
| `scripts/test-units.mjs` | No `@wms` plugin, no skipping. Bundles every `web/tests/*.test.ts` and runs the `web/*.test.mjs` too. |
| `web/tests/routes.test.ts` | New (5 tests): every route the player writes down resolves to an operation (api.json or PENDING); the stream is a socket; no `posterUrl`/`mediaUrl(`/`serverBase`/`getToken`/`streamUrl`/`new WebSocket(`/`fetch(` in the player's files; text files go to the host's save and a host that refuses or fails is no crash; storage fallback. `playPaths.test.mjs` has the test of `startOf`/`startQuery`. |

## Results

`node scripts/test-units.mjs`: 167 tests, 0 failing (109 in `web/tests/*.test.ts` through esbuild, 58 in `web/*.test.mjs`). `npx tsc --noEmit -p .`: nothing in my files except
the stylesheet imports (see below). `node scripts/build.mjs player controllers` builds.

## Gaps (what a frame cannot do yet)

1. **Binary downloads.** A save state file, a clip (WebM) and a battery file are bytes; `witty.save` takes text. They are offered as an `<a download>` of a blob
   address, which does nothing in a frame without downloads. Needs: `witty.save` with bytes (base64), or `allow-downloads` on the view's frame.
2. **An emulator's own desktop** (`kasmSocket`, an `<iframe>` of the server's desktop page with a ticket). A view has no address of the server and no `frame-src`; the player says so
   and offers Back. A view only has the stream (WebRTC) for emulators that stream. Needs: a frame of the host's, or a noVNC client over `socket('kasmSocket', ...)`.
3. **Storage.** The frame has an opaque origin: `localStorage` throws. Mode, touch on/off, the settings level, the device name (the touch layouts are saved under it) and the seats
   are kept until the page closes only. Needs: a per-person store on the bridge (or the module's own route for a device's choices).
4. **Back of the host.** The player's menu closes with Esc, a controller's B and the browser's Back (`popstate`); the host's own Back (`witty.on('back')`) is not wired.
5. **Closing a game** goes to the game's page by `navigate({ item })`. In the host, if that refuses, the view closes (`witty.close()`).
6. **Stylesheets in tsc.** TypeScript 7 reports TS2882 for `import './x.css'`: `tsconfig.json` needs a `declare module '*.css'` (a `web/app/css.d.ts`), not mine.

## api.json / bridge needs (for the lead)

- **`DELETE /play/{sid}/seats/{user}`**: a view has no user number (`hello.person` has `name` and `admin`), so the player sends the word `me`. The route must take `me` for the caller.
- **`GET /game-profiles/export`**: the old call repeated `id=1&id=2`; the bridge's query holds one value a key and the route reads one value as one id, so the controllers view asks once per profile and puts the files together.
- **Starting the player with options** from another view (Resume, a save slot, safe mode, a standalone emulator, a seat): `shell/openPlayer.ts` does `navigate({ view: 'player?item=12&resume=1' })`
  for lack of a `params` on `navigate`. The host must pass what follows `?` as the hello's `params` (as the library's `navigate({ page: 'x?item=1' })` does for pages), or `navigate` needs `params`.
  A plain Play is `witty.play(item)`, which `extends.players` sends to this view with `{ item }`.
- **Binary routes** (the bezel, a save's thumbnail and file, the background, the screenshot): `api.binaryUrl` expects `{ contentType, base64 }` or `{ url }` from them. The save, thumb, bezel, background and screenshot GETs of api.json must answer so.
- **Uploads** (`POST /game-bezels?name=`, `POST /games/{id}/patches?name=`, `POST /games/{id}/cheats/import`, `PUT /games/{id}/saves/{slot}/file`, `PUT /game-background/image`, `POST /game-profiles/import`): one Blob as the body (octet-stream), the file name in `?name=`.
- Not mine, seen on the way: `app/pages/GameReview.tsx` imports the deleted `spec/specs/fixgame` and `gameReview`; `pages/games/Library.tsx` imports the deleted `spec/specs/gameLibrary`;
  `pages/games/Details.tsx` imports `SaveSlot` from the deleted `web/index.ts` (it is in `web/saves.ts`); `PlayConsoles.tsx`, `PlayLibraryView.tsx` and `sdui/render/GameBio.tsx` still call
  `mediaUrl`/`posterUrl`.
