# Web: the settings pages as views

Four views replace the old Settings sections of the server's web app (API 6 `register.tsx`). Each starts with `boot()`
from `web/app/boot.tsx` and holds no token: every call goes over the view bridge through `web/app/api.ts`.

## Old section to new view

| Old (API 6) | View | Entry |
|---|---|---|
| Settings `gaming` (GamingSettings) | `store`, path `/gaming` | `web/app/views/store.tsx` |
| Settings `games-support` | `store`, `/games-support` | same |
| Settings `emulators` | `store`, `/emulators` | same |
| Performance profiles | `store`, `/performance` (also inside `/gaming`) | same |
| Region order | `store`, `/region-order` (also inside `/gaming`) | same |
| Console photos | `store`, `/console-photos` (also the setup step) | same |
| Settings `game-metadata` (GameSources, PageHead "Game metadata") | `metadata` | `views/metadata.tsx` |
| Settings `games` (GameTitlesSetting + GameSettingsPage) | `preferences` | `views/preferences.tsx` |
| Setup step `games` (GamesSetup) | `setup` | `views/setup.tsx` |

The store view chooses its first path from `hello.params.section` (one of `gaming`, `games-support`, `emulators`,
`performance`, `region-order`, `console-photos`; or `params.path`, a path of the view). Non-administrators only get
`/games-support`; the others redirect there. The tabs (Consoles & cores, What this server plays, Standalone emulators,
Console photos) are router links inside the view.

## Per file

- `pages/CoresStore.tsx`: now the store view's layout and routes (was the tabbed page of WittyPlay Online's settings).
- `pages/PlaySettings.tsx`: deleted. It was a hub of links into other pages. Where its entries live now: My game settings is the
  `preferences` view; Cores & emulators and Console photos are the `store` view; Libraries, WittyPlay options (module
  settings), Controllers, Friends and privacy are the host's menus and SDUI pages; Layout, tabs and buttons
  (`LookSetting`), Game pictures (`PlayPictures`) and Controller mapping (`ControllersScreen`) are owned by the library and
  player helpers and need a place in their views or a menu entry.
- `pages/settings/GamingCustom.tsx`: the XMLHttpRequest upload is gone. A core and an add-on file go up with
  `upload('POST', path, file)`, one file per call; the password, the replaced core, the checksum and the file name travel
  in the call's query, before the bytes. No progress events: the dialog shows an indeterminate `<progress>`.
- `pages/settings/Gaming.tsx`: the install fallback read `e.data.alternative` of the problem; the bridge's `ApiError` has no
  data, so the next core is now offered only on a 404 (it was already the fallback).
- `pages/settings/OpenLink.tsx` (new): a link that asks the host to open a view or page (`host().navigate`); replaces
  `<Link to="/settings/...">` for My game settings, Game metadata and Libraries. Links between store paths stay router links.
  The link to the online games guide in Gaming.tsx became plain text.
- `pages/GameMeta.tsx`: `mediaUrl`/`artPreviewUrl` are gone; screenshots and match results use `ArtImg` (`useBinaryUrl`).
- `pages/settings/{ConsolePhotos,Performance,Emulators}.tsx`, `setup/Games.tsx`: `api` now from `../../api`.
- `pages/setup/Games.tsx`: unchanged in behaviour. The `setup` view gives it `next` = `close({ done: true })`,
  `back` = `close()`, `goTo('media')` = `navigate({ page: 'libraries' })`, `info` from `params.info`, `added = []` (it reads
  the games libraries itself).
- Kept as they were (no network or token use): `Emulators.tsx`, `GamesSupport.tsx`, `RegionOrder.tsx`, `SwitchRow.tsx`,
  `GameTitlesSetting.tsx`, the CSS files.

## Gaps and api.json needs

1. `PUT /secrets/{name}` (pending op `putGameSecret`): game metadata keys (`GameKeyFields`/`saveGameKeys`, also the setup step) still
   write through it. They belong in `settings.json` secrets edited by the host's settings pages; the page is kept until that
   is decided.
2. `PUT /gaming/settings` (region order, streaming, GPU options, the `gaming*` values): these keys are typed in
   `settings.json` now; the pages still read and write the old map through `gaming/settings`. Needs the operation, or to move
   to the host's settings editor.
3. Custom core uploads need api.json operations with `application/octet-stream` bodies and the query parameters `password`,
   `replaces`, `sha256`, `name` on `staged/upload`, and `password`, `name` on `cores/{id}/files`. A password in a query is not
   good: prefer a first call that checks the password and returns a short ticket, then the upload with the ticket.
4. Art previews (`GameShots`, match dialog posters): `ArtImg` asks a module route for the picture (`binaryUrl`); the route that
   serves `art[].url` and `candidate.poster` (a game source's picture, proxied) needs an operation answering
   `{contentType, base64}` or `{url}`.
5. The install error's `alternative` core (a core with no build for this machine) is lost with `ApiError.data`: either put it in
   the problem `code` or add `alternative` to the install answer.
6. `host().navigate({ page: 'libraries' })`, `{ view: 'preferences' }`, `{ view: 'metadata' }`: the targets are assumed; check
   the ids the host knows. Same for `close({ done: true })` as the setup step's "continue".
7. `GET /libraries` and `GET /users` are PENDING in `api.ts` (listGameLibraries, listGameUsers).
8. Entries of the old PlaySettings hub that nothing owns yet are listed above under `PlaySettings.tsx`.
9. `localStorage` (the "get a key" hint dismissal in `GameMeta.tsx`) is not available in a sandboxed frame; the call is in a
   try, so the hint just shows each time.

## Verification

`npx tsc --noEmit -p .` shows no error in these files other than modules of `web/app/host` still missing
(`ui`, `components/common`, `components/LegalNote`, `components/WebLink`, `pages/setup/plan`, `theme`, `base.css`,
`*.css` declarations) and implicit `any` in `Emulators.tsx` that come from the missing `ui`. The build of the four views
stops at the same missing kit files.
