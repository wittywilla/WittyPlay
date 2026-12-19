# The manifest: API 6 to API 7

WittyPlay's manifest was three files (`module.json`, `integration.json`, `sdui.json`) and a Go table of settings.
It is now the module API 7 files at the repository root. The pages (`web/`) are views built into `web/dist/<view>/`.

## What became what

| API 6 | API 7 |
|---|---|
| `module.json` identity, `minServer`/`maxServer` | `witty.json`: id `wittyplay`, version `0.10.0-alpha`, `api: "7"`, `server: ">=0.10.0-alpha <0.11.0"` |
| `module.json` `group`, `summary`, `needs`, `updates`, `stays` | `categories`, `summary`, `docs/description.md` (from README's "What it does") |
| `module.json` `permissions` network, programs, devices, data | `permissions`, each with a `why` (below) |
| `module.json` `capabilities.logTopics` | `declares.logTopics` (id, label, description; waits on sdk/sockets) |
| `module.json` `capabilities.doctor` (`host`) | `extends.checks` `host` |
| `module.json` `capabilities.dockerSettings` | `settings.json`, every `docker.*` key |
| `module.json` `capabilities.ipc` | nothing: the runner and the input agent are programs of the module, spoken to by the `wittyplay-ipc` crate |
| `integration.json` `scan` | `extends.scan` (libraryKinds games, describe, identify, 74 extensions, facet `console`) and `declares.libraryKinds` |
| `integration.json` `network.hosts` | `permissions` `network` `hosts` (11 hosts of the file, the libretro core download server and the emulator release hosts of `emulators/catalog.go`) |
| `integration.json` `data`, `lifecycle` | `data` (`backup: saves`, `uninstall: ask`, `personal: true`) |
| `integration.json` `http` (141 paths, 182 method-and-path pairs) | `api.json` with 182 operations |
| `integration.json` `web.routes` | `views` (below) and the SDUI pages |
| `integration.json` `web.settings` | `extends.menus` (admin: `gaming`, `game-metadata`; account: `games`), each opening a view; `settingsPage` (placement, search words, the "Setting up consoles" note) |
| `integration.json` `web.setup` | `extends.setup` `games`, running page `wittyplay-setup`, with `after`, `version` and `later` |
| `integration.json` `web.takeover`, `cards`, `navFold` | the page `wittyplay-library` (match libraryKind games) with a NativeView, `cardStyles`, `folds` (see Gaps) |
| `sdui.json` pages, inserts, presets, sources, navigation, theme | `screens.json`, the same ids; sdui 9 |
| `sdui.json` `commands` (method and path) | `screens.json` `commands` with `call` (the operationId) |
| `sdui.json` `settings` rows | `settings.json` (`showConsoles`, `onlyPlayable` with `x-witty-scope: person`) |
| `settings.go` `Settings` (the player's 69 layered settings) | `settings.json`, every key, person scope. The layers (server, console, game) stay behind `getGameSettings` and `putGameSettings`; `settings.json` is the schema and the person's own defaults |
| the `gaming*` text settings of `api/gaming_settings.go` | `settings.json`, typed (integers, booleans, enums, arrays). Keys, defaults and ranges are the Go validators'. Where Go kept text, the module stores the typed value |
| the host secrets of `api/gamesources.go` | `settings.json` keys with `x-witty-secret` (`igdbClientId`, `igdbClientSecret`, `rawgKey`, `tgdbKey`, `ssUser`, `ssPassword`, `ssDevId`, `ssDevPassword`, `retroAchievementsKey`) and the `secrets` capability |
| `api/corebuilds.txt`, `emulators/manifest.json` | `builds.json` (248 core builds, 35 emulator builds: the module's catalogue); `native.json` (the schema 7 list the host verifies against, made from it at release) |
| `facade.json` | not read by anything in API 7 |

### Files deleted

`module.json`, `integration.json`, `sdui.json` and `facade.json`, with `go.mod` and `go.sum`, are gone: nothing reads them. `screens.json` holds every page, insert, preset, source, navigation entry and command `sdui.json` had; its `settings` rows are in `settings.json`. The SDUI kit under `sdui/kit` (a writer and a schema for `sdui.json` format 1) went with it: `witty screens check` is the check for `screens.json`.

## Files made

`witty.json`, `api.json`, `settings.json`, `screens.json`, `builds.json`, `native.json`, `scripts/pin-native.mjs` (with its test), `docs/description.md`, this file.

## Views

Each view's root is `web/dist/<view>` (built from `web/`; until it is built `witty check` says WM1004 for each root).

| View | From | Fallback page | Features |
|---|---|---|---|
| `player` | `/game/:id`, the game player | none (Apple TV plays with its own player) | fullscreen, pointer-lock, gamepad, autoplay |
| `games` | `/wittyplay/*`, `/games`, `/games/library/:id`, `/games/game/:id`, review, pictures, details | `wittyplay` | gamepad |
| `controllers` | `/controllers`: controller setup and the touch layout editor | `wittyplay-controllers` | gamepad |
| `couch` | `/big/*`: couch mode | `wittyplay` | fullscreen, gamepad |
| `store` | Settings, Games & emulators (consoles, cores, standalone emulators, custom cores, performance, region order) | `wittyplay-store` | |
| `metadata` | Settings, Game metadata (sources, keys, order) | none | |
| `preferences` | My game settings | `wittyplay-settings` | |
| `setup` | the first-run step | `wittyplay-setup` | |

`extends.players` sends `game` items to `player`. The NativeViews of `screens.json` are `wittyplay.games` (the library page, and the detail page of a game with `item`) and `wittyplay.controllers`; each has its original sections as fallback children.

## Permissions

| Capability | Why |
|---|---|
| `data` | its database, saves, screenshots, unpacked games and cores |
| `library.read`, `library.write` | the games libraries and their games, as the person; rescans and the review of a library |
| `media.read` | a game's file |
| `users.read` | friends' names |
| `secrets` | the keys of the details sources |
| `jobs` | downloads, refreshes and conversions in Tasks |
| `sessions` (waits on sdk/sockets) | starting a game is refused when the server says no |
| `audit` (waits on sdk/sockets) | who installed, approved or removed a core, console or emulator |
| `network` hosts | the 23 hosts: the 11 of `integration.json`, `buildbot.libretro.com`, and the emulators' release hosts |
| `network.listen.lan` with `ports` udp 40000 to 40999 (waits on sdk/sockets) | WebRTC media. Go has one setting, `gamingUdpPort`: it must lie in this range |
| `programs` | `tool:ffmpeg`, `wittyplay-game-runner`, `wittyplay-input-agent` |
| `devices` `gpu` | drawing and encoding on the graphics card |
| `native.run` (waits on sdk/sockets) | the cores and emulators listed in `native.json` (empty until a release pins them) |

The process `main` runs on demand and stops after 5 minutes idle; its limits (memory 4 GB, 8 cores, 64 processes) are provisional and cover the runners it starts.

## Waiting on the SDK

`witty check --strict` reports these, which the SDK branches have not merged (sdk/sockets). Each stays in the files.

| Field | Where | Waits on |
|---|---|---|
| capability `sessions` | `witty.json` permissions | sdk/sockets |
| capability `audit` | `witty.json` permissions | sdk/sockets |
| capability `native.run` and `native.json` | `witty.json`, root | sdk/sockets |
| `settingsPage` | `witty.json` | sdk/sockets |
| `after`, `version`, `later` of an `extends.setup` entry | `witty.json` | sdk/sockets |
| `declares.logTopics` as `{id, label, description}` objects | `witty.json` | sdk/sockets |
| more than 64 `extends.scan.extensions` (74 are there; the limit is 256) | `witty.json` | sdk/sockets |
| `requestBody` of `application/octet-stream` on the 8 upload routes (accepted today) | `api.json` | sdk/sockets |
| `"format": "uri"`, `"x-witty-egress": true` on `customCoreUrl` (accepted today) | `settings.json` | sdk/sockets |
| `ports` on the `network.listen.lan` permission | `witty.json` | sdk/sockets |
| `x-witty-socket: true` on `openPlayStreamSocket`, `kasmSocket` | `api.json` | sdk/sockets (accepted by `witty check` today) |
| the event `session.stopped` | `witty.json` `events.subscribe` | sdk/sockets (accepted today) |
| `folds`, `cardStyles`, the page `wittyplay-game` (kind detail, match mediaKind game), NativeViews with fallback children | `screens.json` | sdk/host-tv |

The route keys `x-witty-item`, `x-witty-plays`, `x-witty-confirm`, `x-witty-time-limit` and `x-witty-answer-limit` carry what `integration.json` said (the server checks the person may see the game; the route counts as playing; the administrator's password; time and answer limits). `witty check` accepts them but no host reads them yet. `x-witty-max-body` is in bytes.

## Operations

182 operations. operationIds are unique and in camelCase. The Go handler is `file:function` of `WittyPlay-go` (the Docker routes are in `rpc/`).

| Method | Path | operationId | Auth | Go handler |
|---|---|---|---|---|
| GET | `/consoles/{console}/controls` | `getConsoleControls` | user | `api/controls.go:handleGameControls` |
| PUT | `/consoles/{console}/controls` | `putConsoleControls` | user | `api/controls.go:handlePutGameControl` |
| GET | `/game-controllers` | `listGameControllers` | user | `api/profiles.go:handleGameControllers` |
| GET | `/game-profiles` | `listGameProfiles` | user | `api/profiles.go:handleGameProfiles` |
| POST | `/game-profiles` | `createGameProfile` | user | `api/profiles.go:handleGameProfileCreate` |
| GET | `/game-profiles/resolve` | `resolveGameProfile` | user | `api/profiles.go:handleGameProfileResolve` |
| GET | `/game-profiles/export` | `exportGameProfiles` | user | `api/profiles.go:handleGameProfileExport` |
| POST | `/game-profiles/import` | `importGameProfiles` | user | `api/profiles.go:handleGameProfileImport` |
| GET | `/game-profiles/{id}` | `getGameProfile` | user | `api/profiles.go:handleGameProfileGet` |
| PUT | `/game-profiles/{id}` | `putGameProfile` | user | `api/profiles.go:handleGameProfilePut` |
| DELETE | `/game-profiles/{id}` | `deleteGameProfile` | user | `api/profiles.go:handleGameProfileDelete` |
| POST | `/game-profiles/{id}/copy` | `copyGameProfile` | user | `api/profiles.go:handleGameProfileCopy` |
| POST | `/game-profiles/{id}/active` | `setActiveGameProfile` | user | `api/profiles.go:handleGameProfileActive` |
| GET | `/game-background` | `getGameBackground` | user | `api/background.go:handleGameBackgroundGet` |
| PUT | `/game-background` | `putGameBackground` | user | `api/background.go:handleGameBackgroundPut` |
| DELETE | `/game-background` | `deleteGameBackground` | user | `api/background.go:handleGameBackgroundDelete` |
| GET | `/game-background/image` | `getGameBackgroundImage` | user | `api/background.go:handleGameBackgroundImage` |
| PUT | `/game-background/image` | `putGameBackgroundImage` | user | `api/background.go:handleGameBackgroundUpload` |
| POST | `/games/{id}/prepare` | `prepareGame` | user | `api/play.go:handleGamePrepare` |
| POST | `/games/{id}/play` | `playGame` | user | `api/play.go:handleGamePlay` |
| POST | `/games/{id}/play/emulator` | `playGameEmulator` | user | `api/emulators.go:handleGamePlayEmulator` |
| GET | `/games/{id}/saves` | `listGameSaves` | user | `api/saves.go:handleGameSaves` |
| PATCH | `/games/{id}/saves/{slot}` | `renameGameSave` | user | `api/saves.go:handleGameSaveRename` |
| DELETE | `/games/{id}/saves/{slot}` | `deleteGameSave` | user | `api/saves.go:handleGameSaveDelete` |
| GET | `/games/{id}/saves/{slot}/thumb` | `getGameSaveThumb` | user | `api/saves.go:handleGameSaveThumb` |
| GET | `/games/{id}/saves/{slot}/file` | `exportGameSave` | user | `api/saves.go:handleSaveExport` |
| PUT | `/games/{id}/saves/{slot}/file` | `importGameSave` | user | `api/saves.go:handleSaveImport` |
| GET | `/games/{id}/battery` | `exportGameBattery` | user | `api/saves.go:handleBatteryExport` |
| PUT | `/games/{id}/battery` | `importGameBattery` | user | `api/saves.go:handleBatteryImport` |
| GET | `/games/{id}/shots/{name}` | `getGameShot` | user | `api/rooms.go:handleGameShot` |
| DELETE | `/games/{id}/shots/{name}` | `deleteGameShot` | user | `api/rooms.go:handleGameShotDelete` |
| GET | `/games/playing` | `listGamesPlaying` | user | `api/seats.go:handleGamesPlaying` |
| POST | `/play/join` | `joinPlay` | user | `api/seats.go:handlePlayJoin` |
| GET | `/play/{sid}` | `getPlay` | user | `api/play.go:handlePlayGet` |
| DELETE | `/play/{sid}` | `stopPlay` | user | `api/play.go:handlePlayStop` |
| GET | `/play/{sid}/stream` | `openPlayStreamSocket` | user | `api/play.go:handlePlayStreamWS` |
| POST | `/play/{sid}/stream` | `offerPlayStream` | user | `api/play.go:handlePlayStream` |
| POST | `/play/{sid}/action` | `actPlay` | user | `api/play.go:handlePlayAction` |
| GET | `/play/{sid}/stats` | `getPlayStats` | user | `api/rooms.go:handlePlayStats` |
| GET | `/play/{sid}/screenshot` | `getPlayScreenshot` | user | `api/rooms.go:handlePlayScreenshot` |
| POST | `/play/{sid}/screenshot` | `keepPlayScreenshot` | user | `api/rooms.go:handlePlayScreenshotKeep` |
| POST | `/play/{sid}/invite` | `invitePlay` | user | `api/seats.go:handlePlayInvite` |
| POST | `/play/{sid}/room` | `openPlayRoom` | user | `api/rooms.go:handlePlayRoom` |
| GET | `/play/{sid}/seats` | `listPlaySeats` | user | `api/seats.go:handlePlaySeats` |
| PUT | `/play/{sid}/seats/{user}` | `movePlaySeat` | user | `api/rooms.go:handlePlaySeatMove` |
| DELETE | `/play/{sid}/seats/{user}` | `leavePlaySeat` | user | `api/seats.go:handlePlaySeatLeave` |
| GET | `/docker/status` | `getDockerStatus` | admin | `rpc/docker.go:serveStatus` |
| GET | `/docker/diagnostics` | `getDockerDiagnostics` | admin | `rpc/docker.go:serveDiagnostics` |
| GET | `/docker/settings` | `getDockerSettings` | admin | `rpc/docker.go:serveSettings` |
| PUT | `/docker/settings` | `putDockerSettings` | admin | `rpc/docker.go:serveSetSettings` |
| GET | `/docker/emulators` | `listDockerEmulators` | admin | `rpc/docker.go:serveCatalog` |
| GET | `/docker/installed` | `listDockerInstalled` | admin | `rpc/docker.go:serveInstalled` |
| GET | `/docker/emulators/{id}/install` | `getDockerEmulatorInstall` | admin | `rpc/docker.go:serveJob` |
| POST | `/docker/emulators/{id}/install` | `installDockerEmulator` | admin | `rpc/docker.go:serveInstall` |
| DELETE | `/docker/emulators/{id}/install` | `cancelDockerEmulatorInstall` | admin | `rpc/docker.go:serveCancelInstall` |
| DELETE | `/docker/emulators/{id}` | `uninstallDockerEmulator` | admin | `rpc/docker.go:serveUninstall` |
| GET | `/docker/emulators/{id}/manual` | `getDockerEmulatorManual` | admin | `rpc/docker_manual.go:serveManual` |
| POST | `/docker/emulators/{id}/manual` | `addDockerEmulatorManual` | admin | `rpc/docker_manual.go:serveAddManual` |
| GET | `/docker/own` | `getDockerOwn` | admin | `rpc/docker_own.go:serveOwn` |
| PUT | `/docker/own` | `putDockerOwn` | admin | `rpc/docker_own.go:serveSetOwn` |
| GET | `/docker/emulators/{id}/settings` | `getDockerEmulatorSettings` | user | `rpc/docker.go:serveEmuSettings` |
| PUT | `/docker/emulators/{id}/settings` | `putDockerEmulatorSettings` | user | `rpc/docker.go:serveSetEmuSettings` |
| GET | `/docker/sessions` | `listDockerSessions` | user | `rpc/docker.go:serveSessions` |
| POST | `/docker/sessions/{sid}/connect` | `connectDockerSession` | user | `rpc/docker.go:serveConnect` |
| POST | `/docker/sessions/{sid}/pause` | `pauseDockerSession` | user | `rpc/docker.go:servePause` |
| POST | `/docker/sessions/{sid}/resume` | `resumeDockerSession` | user | `rpc/docker.go:servePause` |
| DELETE | `/docker/sessions/{sid}` | `stopDockerSession` | user | `rpc/docker.go:serveStop` |
| GET | `/kasm/{sid}/{ticket}/{rest...}` | `kasmSocket` | ticket | `api/docker_routes.go:handleKasm` |
| GET | `/games/settings/schema` | `getGameSettingsSchema` | user | `api/options.go:handleGameSettingsSchema` |
| GET | `/games/settings` | `getGameSettings` | user | `api/options.go:handleGameSettingsGet` |
| PUT | `/games/settings` | `putGameSettings` | user | `api/options.go:handleGameSettingsPut` |
| POST | `/games/settings/validate` | `validateGameSettings` | user | `api/options.go:handleGameSettingsValidate` |
| GET | `/games/recent` | `listRecentGames` | user | `api/gamemeta.go:handleGamesRecent` |
| GET | `/games/{id}/core-options` | `getGameCoreOptions` | user | `api/options.go:handleGameCoreOptions` |
| GET | `/games/{id}/meta` | `getGameMeta` | user | `api/gamemeta.go:handleGameMeta` |
| PUT | `/games/{id}/meta` | `putGameMeta` | user | `api/gamemeta.go:handleGameMetaPut` |
| GET | `/games/{id}/cheats` | `getGameCheats` | user | `api/cheats.go:handleGameCheats` |
| PUT | `/games/{id}/cheats` | `putGameCheats` | user | `api/cheats.go:handleGameCheatsPut` |
| POST | `/games/{id}/cheats/import` | `importGameCheats` | user | `api/cheats.go:handleGameCheatsImport` |
| GET | `/games/{id}/patches` | `listGamePatches` | user | `api/patches.go:handleGamePatches` |
| POST | `/games/{id}/patches` | `addGamePatch` | user | `api/patches.go:handleGamePatchAdd` |
| PUT | `/games/{id}/patches/{patch}` | `putGamePatch` | user | `api/patches.go:handleGamePatchPut` |
| DELETE | `/games/{id}/patches/{patch}` | `deleteGamePatch` | user | `api/patches.go:handleGamePatchDelete` |
| GET | `/game-bezels` | `listGameBezels` | user | `api/bezels.go:handleBezels` |
| POST | `/game-bezels` | `addGameBezel` | user | `api/bezels.go:handleBezelAdd` |
| GET | `/game-bezels/{bezel}` | `getGameBezel` | user | `api/bezels.go:handleBezelImage` |
| DELETE | `/game-bezels/{bezel}` | `deleteGameBezel` | user | `api/bezels.go:handleBezelDelete` |
| GET | `/games/online/me` | `getOnlineMe` | user | `api/online.go:handlePlayOnlineMe` |
| PUT | `/games/online/me` | `putOnlineMe` | user | `api/online.go:handlePlayOnlineMePut` |
| GET | `/games/online/friends` | `listOnlineFriends` | user | `api/online.go:handlePlayFriends` |
| GET | `/games/online/invites` | `listOnlineInvites` | user | `api/invites.go:handleInvites` |
| POST | `/games/online/friends/{user}/invite` | `inviteOnlineFriend` | user | `api/invites.go:handleInviteSend` |
| POST | `/games/online/invites/{id}/accept` | `acceptOnlineInvite` | user | `api/invites.go:handleInviteAccept` |
| DELETE | `/games/online/invites/{id}` | `dropOnlineInvite` | user | `api/invites.go:handleInviteDrop` |
| GET | `/games/online/kids/{user}` | `getOnlineKidsFriends` | admin | `api/online.go:handlePlayKidsFriends` |
| PUT | `/games/online/kids/{user}` | `putOnlineKidsFriends` | admin | `api/online.go:handlePlayKidsFriendsPut` |
| GET | `/games/consoles` | `listGameConsoles` | user | `api/consoles.go:handleGameConsoles` |
| GET | `/games/scanning` | `getGamesScanning` | user | `api/scan_found.go:handleGamesScanning` |
| GET | `/games/modes` | `listGameModes` | user | `api/consoles.go:handleGameModes` |
| GET | `/games/{id}/emulators` | `listGameEmulators` | user | `api/consoles.go:handleGameEmulators` |
| GET | `/gaming` | `getGaming` | admin | `api/cores.go:handleGaming` |
| GET | `/gaming/settings` | `getGamingSettings` | admin | `api/gaming_settings.go:handleGamingSettingsGet` |
| PUT | `/gaming/settings` | `putGamingSettings` | admin | `api/gaming_settings.go:handleGamingSettingsPut` |
| GET | `/gaming/core-fixes` | `listCoreFixes` | admin | `api/corefixes.go:handleCoreFixes` |
| GET | `/gaming/profiles` | `listPerformanceProfiles` | admin | `api/performance.go:handleProfilesGet` |
| PUT | `/gaming/profiles/{id}` | `putPerformanceProfile` | admin | `api/performance.go:handleProfilePut` |
| GET | `/gaming/cores/{id}/install` | `getCoreInstall` | admin | `api/cores.go:handleCoreInstallProgress` |
| POST | `/gaming/cores/{id}/install` | `installCore` | admin | `api/cores.go:handleCoreInstall` |
| DELETE | `/gaming/cores/{id}` | `removeCore` | admin | `api/cores.go:handleCoreRemove` |
| DELETE | `/gaming/unpacked` | `clearUnpacked` | admin | `api/cores.go:handleUnpackedClear` |
| GET | `/gaming/consoles/{console}/core` | `getConsoleCore` | admin | `api/cores.go:handleConsoleCoreGet` |
| PUT | `/gaming/consoles/{console}/core` | `putConsoleCore` | admin | `api/cores.go:handleConsoleCore` |
| GET | `/gaming/games/{id}/core` | `getGameCore` | admin | `api/cores.go:handleGameCoreGet` |
| PUT | `/gaming/games/{id}/core` | `putGameCore` | admin | `api/cores.go:handleGameCorePut` |
| GET | `/gaming/custom` | `getCustomCores` | admin | `api/custom.go:handleCustomGet` |
| PUT | `/gaming/custom/enabled` | `putCustomEnabled` | admin | `api/custom.go:handleCustomEnable` |
| POST | `/gaming/custom/staged/upload` | `stageCustomUpload` | admin | `api/custom.go:handleStageUpload` |
| POST | `/gaming/custom/staged/url` | `stageCustomUrl` | admin | `api/custom.go:handleStageURL` |
| POST | `/gaming/custom/staged/placed` | `stageCustomPlaced` | admin | `api/custom.go:handleStagePlaced` |
| POST | `/gaming/custom/staged/{token}/approve` | `approveCustomStaged` | admin | `api/custom.go:handleStageApprove` |
| DELETE | `/gaming/custom/staged/{token}` | `cancelCustomStaged` | admin | `api/custom.go:handleStageCancel` |
| PUT | `/gaming/custom/cores/{id}` | `putCustomCore` | admin | `api/custom.go:handleCustomCorePut` |
| DELETE | `/gaming/custom/cores/{id}` | `deleteCustomCore` | admin | `api/custom.go:handleCustomCoreDelete` |
| POST | `/gaming/custom/cores/{id}/reapprove` | `reapproveCustomCore` | admin | `api/custom.go:handleCustomReapprove` |
| POST | `/gaming/custom/cores/{id}/rollback` | `rollbackCustomCore` | admin | `api/custom.go:handleCustomRollback` |
| POST | `/gaming/custom/cores/{id}/files` | `addCustomCoreFiles` | admin | `api/custom.go:handleCustomFiles` |
| POST | `/gaming/custom/consoles` | `createCustomConsole` | admin | `api/custom.go:handleCustomConsolePost` |
| PUT | `/gaming/custom/consoles/{id}` | `putCustomConsole` | admin | `api/custom.go:handleCustomConsolePut` |
| DELETE | `/gaming/custom/consoles/{id}` | `deleteCustomConsole` | admin | `api/custom.go:handleCustomConsoleDelete` |
| GET | `/games/home` | `getGamesHome` | user | `api/home.go:handleGamesHome` |
| GET | `/games/{id}/check` | `checkGame` | user | `api/home.go:handleGameCheck` |
| POST | `/setup/games` | `setupGames` | admin | `api/setup.go:handleSetupGames` |
| GET | `/libraries/{id}/games/review` | `reviewGamesLibrary` | admin | `api/games_review.go:handleGameReview` |
| POST | `/libraries/{id}/games/review/apply` | `applyGamesReview` | admin | `api/games_review.go:handleGameReviewApply` |
| GET | `/libraries/{id}/games/import` | `getGamesImport` | admin | `api/games_review.go:handleGameImport` |
| GET | `/games/{id}/versions` | `listGameVersions` | user | `api/games_review.go:handleGameVersions` |
| PUT | `/games/{id}/version` | `pickGameVersion` | admin | `api/games_review.go:handleGameVersionPick` |
| POST | `/games/{id}/split` | `splitGame` | admin | `api/games_review.go:handleGameSplit` |
| PUT | `/games/{id}/console` | `putGameConsole` | admin | `api/games_review.go:handleGameConsoleFix` |
| POST | `/games/{id}/not-a-game` | `markNotAGame` | admin | `api/games_review.go:handleGameNotAGame` |
| GET | `/games/facets` | `listGameFacets` | user | `api/gamedetails.go:handleGameFacets` |
| GET | `/games/{id}/metadata` | `getGameMetadata` | user | `api/gamedetails.go:handleGameMetadata` |
| GET | `/games/{id}/art/{n}` | `getGameArt` | user | `api/gamedetails.go:handleGameArt` |
| GET | `/games/{id}/metadata/search` | `searchGameMetadata` | admin | `api/gamedetails.go:handleGameSearch` |
| PUT | `/games/{id}/metadata/match` | `matchGameMetadata` | admin | `api/gamedetails.go:handleGameMatch` |
| DELETE | `/games/{id}/metadata/match` | `unmatchGameMetadata` | admin | `api/gamedetails.go:handleGameUnmatch` |
| POST | `/games/{id}/metadata/refresh` | `refreshGameMetadata` | admin | `api/gamedetails.go:handleGameRefresh` |
| GET | `/gamemeta/status` | `getGameMetaStatus` | admin | `api/gamedetails.go:handleGameMetaStatus` |
| POST | `/gamemeta/refetch` | `refetchGameMeta` | admin | `api/gamedetails.go:handleGameMetaRefetch` |
| GET | `/gamemeta/sources` | `getGameMetaSources` | admin | `api/gamesources.go:handleGameSources` |
| PUT | `/gamemeta/sources` | `putGameMetaSources` | admin | `api/gamesources.go:handlePutGameSources` |
| POST | `/gamemeta/sources/{id}/test` | `testGameMetaSource` | admin | `api/gamesources.go:handleGameSourceTest` |
| GET | `/games/pictures` | `getGamePictures` | user | `api/gamepictures.go:handleGamePictures` |
| PUT | `/games/pictures` | `putGamePictures` | admin | `api/gamepictures.go:handleGamePicturesPut` |
| GET | `/games/pictures/file` | `downloadGamePictures` | admin | `api/gamepictures.go:handleGamePicturesFile` |
| POST | `/games/pictures/check` | `checkGamePictures` | user | `api/gamepictures.go:handleGamePicturesCheck` |
| GET | `/convert/counts` | `getSetupConvertCounts` | admin | `api/wittyplay_convert.go:handleSetupConvertCounts` |
| POST | `/convert` | `startSetupConvert` | admin | `api/wittyplay_convert.go:handleSetupConvertStart` |
| GET | `/games/wittyplay/convert` | `getConvertCounts` | admin | `api/wittyplay_convert.go:handleConvertCounts` |
| POST | `/games/wittyplay/convert` | `startConvert` | admin | `api/wittyplay_convert.go:handleConvertStart` |
| DELETE | `/games/wittyplay/convert` | `stopConvert` | admin | `api/wittyplay_convert.go:handleConvertStop` |
| GET | `/games/wittyplay/convert/status` | `getConvertStatus` | admin | `api/wittyplay_convert.go:handleConvertStatus` |
| GET | `/games/{id}/wittyplay` | `getGameSidecar` | admin | `api/wittyplay_edit.go:handleSidecarGet` |
| PUT | `/games/{id}/wittyplay` | `putGameSidecar` | admin | `api/wittyplay_edit.go:handleSidecarPut` |
| GET | `/games/{id}/wittyplay/picture` | `getGameSidecarPicture` | admin | `api/wittyplay_edit.go:handleSidecarPicture` |
| GET | `/games/{id}/wittyplay/download` | `downloadGameSidecar` | admin | `api/wittyplay_edit.go:handleSidecarDownload` |
| POST | `/games/{id}/wittyplay/import` | `importGameSidecar` | admin | `api/wittyplay_edit.go:handleSidecarImport` |
| POST | `/games/{id}/wittyplay/writeout` | `writeoutGameSidecar` | admin | `api/wittyplay_edit.go:handleSidecarWriteOut` |
| PUT | `/games/{id}/picture` | `putGamePicture` | admin | `api/gamepictures.go:handleGamePicturePut` |
| GET | `/games/brand-logos` | `getBrandLogos` | user | `api/gamelogos.go:handleBrandLogos` |
| PUT | `/games/brand-logos` | `putBrandLogos` | admin | `api/gamelogos.go:handleBrandLogosPut` |
| DELETE | `/games/brand-logos` | `deleteBrandLogos` | admin | `api/gamelogos.go:handleBrandLogosDelete` |
| GET | `/game-logos/{id}/image` | `getBrandLogoImage` | user | `api/gamelogos.go:handleBrandLogoImage` |
| GET | `/games/console-photos` | `getConsolePhotos` | user | `api/consolephotos.go:handleConsolePhotos` |
| PUT | `/games/console-photos` | `putConsolePhotos` | admin | `api/consolephotos.go:handleConsolePhotosPut` |
| GET | `/libraries/{id}/details/refresh` | `getLibraryRefresh` | admin | `api/gamerefresh.go:handleLibraryRefreshState` |
| POST | `/libraries/{id}/details/refresh` | `refreshLibraryDetails` | admin | `api/gamerefresh.go:handleLibraryRefresh` |
| GET | `/console-photos/{id}` | `getConsolePhoto` | user | `api/consolephotos.go:handleConsolePhoto` |
| GET | `/console-photos/{id}/image` | `getConsolePhotoImage` | user | `api/consolephotos.go:handleConsolePhotoImage` |
| PUT | `/console-photos/{id}/variant` | `putConsolePhotoVariant` | admin | `api/consolephotos.go:handleConsolePhotoVariant` |
| GET | `/items/{id}/achievements` | `getItemAchievements` | user | `api/achievements.go:handleItemAchievements` |
| GET | `/items/{id}/achievements/badge/{badge}` | `getItemAchievementBadge` | user | `api/achievements.go:handleItemAchievementBadge` |

The `/docker/` routes were one catch-all handler (`api/docker_routes.go:handleDocker`) in front of the `rpc` mux; each now has its own operation. `GET /play/{sid}/stream` and `GET /kasm/...` are the WebSocket routes.

## Parity rows (module.json, integration.json, sdui.json)

State is `full`, `partly: what's missing` or `elsewhere: which crate`. The test column is the command that proves a manifest row until the module program has its own tests.

| Row | State | Test and place |
|---|---|---|
| PLAY-198 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-199 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-200 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-201 | full: the page is wrapped in a NativeView `wittyplay.games` whose children are the original sections (waits on sdk/host-tv for SD3007 checks) | `witty screens check --strict`; in `screens.json` `wittyplay-library` |
| PLAY-202 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-203 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-204 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-205 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-206 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-207 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-208 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-209 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-210 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-211 | full | `witty screens check --strict`; in `screens.json` page of the same id |
| PLAY-212 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-213 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-214 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-215 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-216 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-217 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-218 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-219 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-220 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-221 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-222 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-223 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-224 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-225 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-226 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-227 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-228 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-229 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-230 | full as a declaration; elsewhere: the `wittyplay` crate answers the source | `witty screens check --strict`; in `screens.json` `sources` |
| PLAY-231 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-232 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-233 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-234 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-235 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-236 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-237 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-238 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-239 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-240 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-241 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-242 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-243 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-244 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-245 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-246 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-247 | full: the command names the route by operationId (`call`) | `witty screens check --strict`; in `screens.json` `commands` -> `api.json` |
| PLAY-248 | full | `witty screens check --strict`; in `screens.json` `inserts`/`presets` |
| PLAY-249 | full | `witty screens check --strict`; in `screens.json` `inserts`/`presets` |
| PLAY-250 | full: plus `folds: ["games"]` (waits on sdk/host-tv) | `witty screens check --strict`; in `screens.json` `navigation` |
| PLAY-251 | full | `witty screens check --strict`; in `screens.json` `inserts`/`presets` |
| PLAY-252 | full | `witty check --strict`; in `settings.json` |
| PLAY-253 | full | `witty check --strict`; in `settings.json` (person scope) |
| PLAY-254 | full: `witty.json` `settingsPage.notes` carries the row "Setting up consoles" (waits on sdk/sockets) | `witty check --strict`; in `witty.json` `extends.menus` |
| PLAY-255 | full: view `games`; the page `wittyplay-game` (where a game plays) has `frame: fullscreen` | `witty check --strict`; in `witty.json` `views.games` |
| PLAY-256 | full: the pages are SDUI pages; `wittyplay-game` has `frame: fullscreen` | `witty screens check --strict`; in `screens.json` pages |
| PLAY-257 | full: the pages are SDUI pages; `wittyplay-game` has `frame: fullscreen` | `witty screens check --strict`; in `screens.json` pages |
| PLAY-258 | full: view `games`; the page `wittyplay-game` (where a game plays) has `frame: fullscreen` | `witty check --strict`; in `witty.json` `views.games` |
| PLAY-259 | partly: view `player` with features fullscreen, pointer-lock, gamepad, autoplay; the route `/game/:id` itself is the host's to open for `extends.players` (game) | `witty check --strict`; in `witty.json` `views.player`, `extends.players` |
| PLAY-260 | full: view `controllers` | `witty check --strict`; in `witty.json` `views.controllers` |
| PLAY-261 | partly: the library page and `wittyplay-game` have `tv: full`; the web TV mode screens are not a view, and the TV frame's own chrome (Gaps 4) | `witty screens check --strict`; in `screens.json` |
| PLAY-262 | partly: the library page and `wittyplay-game` have `tv: full`; the web TV mode screens are not a view, and the TV frame's own chrome (Gaps 4) | `witty screens check --strict`; in `screens.json` |
| PLAY-263 | full: view `couch`; its page frame is `fullscreen` (a view has no frame field) | `witty check --strict`; in `witty.json` `views.couch` |
| PLAY-264 | partly: a menu entry opening view `store` / `metadata` / `preferences`; `settingsPage` holds the placement (after channels) and the search words of the module's settings, one for the module: the other two placements (after metadata, after appearance) have no field (Gaps 5) | `witty check --strict`; in `witty.json` `extends.menus`, `views` |
| PLAY-265 | partly: a menu entry opening view `store` / `metadata` / `preferences`; `settingsPage` holds the placement (after channels) and the search words of the module's settings, one for the module: the other two placements (after metadata, after appearance) have no field (Gaps 5) | `witty check --strict`; in `witty.json` `extends.menus`, `views` |
| PLAY-266 | partly: a menu entry opening view `store` / `metadata` / `preferences`; `settingsPage` holds the placement (after channels) and the search words of the module's settings, one for the module: the other two placements (after metadata, after appearance) have no field (Gaps 5) | `witty check --strict`; in `witty.json` `extends.menus`, `views` |
| PLAY-267 | full: `extends.setup` entry `games` runs page `wittyplay-setup` with `after: details`, `version: 2` and `later` (waits on sdk/sockets) | `witty check --strict`; in `witty.json` `extends.setup` |
| PLAY-268 | partly: the page `wittyplay-library` (match libraryKind games) with NativeView; there is no takeover route field (Gaps) | `witty screens check --strict`; in `screens.json` |
| PLAY-269 | partly: `cardStyles: {games: case}`; the art, detail and link flags of cards have no field | `witty screens check --strict`; in `screens.json` `cardStyles` |
| PLAY-270 | full: `folds: ["games"]` on the navigation entry (waits on sdk/host-tv) | `witty screens check --strict`; in `screens.json` `navigation` |
| PLAY-271 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-272 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-273 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-274 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-275 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-276 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-277 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-278 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-279 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-280 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-281 | full | `witty check --strict`; in `witty.json` `permissions` (network hosts) |
| PLAY-282 | full: capability `data`, `data.backup` saves; the store is the module's own SQLite file | `witty check --strict`; in `witty.json` `data` |
| PLAY-283 | partly: `data.uninstall: ask` (the Go "ask-keep-data" asks whether to keep; API 7 asks) | `witty check --strict`; in `witty.json` `data.uninstall` |
| PLAY-590 | full: `declares.logTopics` holds the topic with its label and description (waits on sdk/sockets) | `witty check --strict`; in `witty.json` `declares.logTopics` |
| PLAY-591 | full: `declares.logTopics` holds the topic with its label and description (waits on sdk/sockets) | `witty check --strict`; in `witty.json` `declares.logTopics` |
| PLAY-592 | full: `declares.logTopics` holds the topic with its label and description (waits on sdk/sockets) | `witty check --strict`; in `witty.json` `declares.logTopics` |
| PLAY-593 | full: `declares.logTopics` holds the topic with its label and description (waits on sdk/sockets) | `witty check --strict`; in `witty.json` `declares.logTopics` |
| PLAY-594 | full: `declares.logTopics` holds the topic with its label and description (waits on sdk/sockets) | `witty check --strict`; in `witty.json` `declares.logTopics` |
| PLAY-595 | full: `extends.checks` `host`, answered by `runCheck` of the crate | `witty check --strict`; in `witty.json` `extends.checks` |
| PLAY-596 | full | `witty check --strict`; in `witty.json` |

## Gaps

API 7 or the SDK can't express these yet. Each is either kept in the nearest form or left out, as said. The SDK answered the first ones; the fields they use wait on sdk/sockets (listed above).

1. **Binary request bodies (answered).** The 8 uploads (background image, save state, battery, bezel, patch, custom core upload and files, `.wittyplay` import) have a `requestBody` of `application/octet-stream` and keep their `x-witty-max-body` (the Go limits, all at most 4 GB). One file per call, no multipart: the custom core upload, custom core files, bezel and patch routes take the file's name in the query parameter `name`, and the pages send one call per file.
2. **`web.takeover`** (a games library opens at `/wittyplay/library/{library}`). The page `wittyplay-library` matches libraryKind games and holds a NativeView `wittyplay.games`; no field names a route.
3. **`web.cards`** flags (art, detail, link). Only `cardStyles: {games: case}`.
4. **Frames (answered in part).** There is no view field for a frame. The page where a game plays, `wittyplay-game`, has `frame: fullscreen`; it and the library page have `tv: full`. Not expressible: the web's `tv` frame (its own bars and focus order for `/games/library/:id` and `/games/game/:id`), a `controllers` page frame `app` as a separate rule, and a different layout of the pages on a television than on a phone (the SDUI 9 schema has page `variants`, but their conditions are for profiles, not devices; no device layout was set).
5. **Settings placement (answered in part).** `settingsPage` holds one placement for the module: `after: channels`, 16 search words (the 10 of `gaming` and 6 of `game-metadata`; the Go had 19, the field allows 16) and the "Setting up consoles" note. The placements "after metadata" (`game-metadata`) and "after appearance" (`games`) have no field.
6. **First-run step (answered).** `extends.setup` `games` has `after: details`, `version: 2` and `later` (Settings, Game metadata).
7. **Log topic labels and descriptions (answered).** `declares.logTopics` holds the five of `module.json`.
8. **Scan extensions (answered).** The limit is 256; all 74 console extensions are in `extends.scan.extensions`.
9. **Native hashes.** `api/corebuilds.txt` has no sha256 or size. The module's catalogue of builds is `builds.json` (248 cores with `name`, `os`, `arch`, `kind`; 35 emulators that also carry the `url`, the sha256 and size of the download, the `archive` kind and the program inside it as `entry`; operating systems `windows`, `linux`, `macos` and architectures `x64`, `arm64`, `arm32`, `universal`), which `wittyplay-cores` embeds. `native.json` is the manifest's `native` list (schema 7: `name`, `sha256`, `os`, `arch` as `x86_64`/`aarch64`, `kind` as `library`/`program`, `size`), which the host checks a file against before it may run, and which `node scripts/pin-native.mjs --write` makes (Node 24, no dependencies; without `--write` it only checks). It hashes the file that runs, not the download: a core is the `<id>_libretro.<ext>` inside its nightly zip (its name in the list), an emulator the `entry` inside its archive (its name the last part of the path), opened by the example `unpack-entry` of `wittyplay-emulators`, the code that installs an emulator (a disk image by `hdiutil` on a Mac, so `--archives dmg` there, and the other entries stay as they are). Left out of `native.json` (they stay in `builds.json`), because the pinned schema 7 cannot name them yet: `arm32` cores and the `freebsd` emulator. `SUPPORTED` in the script is the one list of the os/arch pairs `native.json` may hold; when the schema gains linux armv7, linux x86 and FreeBSD, add the pairs there. DuckStation's Linux build is `unlisted` (it is non-commercial, never installed, and its release was withdrawn upstream). A `universal` macOS emulator is one entry for each architecture. The build server republishes cores weekly, so the list must be made again, with the release, from the cores of that day. `wittyplay-cores` and `wittyplay-emulators` have tests that every build of `builds.json` (and every download of the built-in emulator list) has its entry in `native.json`, and that `native.json` follows schema 7. **Still open:** an emulator is a folder of files, but the host verifies one file by name; the program of an archive is pinned, the files beside it are not, and the emulator installer does not yet hand its program to `/v1/native/verify`.
10. **A core from an address (answered).** No `network: any`. The setting `customCoreUrl` (`settings.json`, server scope, `format: uri`, `x-witty-egress: true`) holds the address an administrator gives; `stageCustomUrl` reads it, and its body no longer has `url`. The host lets the module fetch only that address, over what the administrator typed.
11. **A UDP port range.** Go has one `gamingUdpPort`. The manifest's range is 40000 to 40999 (at most 1024); the setting is not limited to it.
12. **Live sockets from views.** The stream, input and control WebSocket, and WebRTC signalling (`offerPlayStream`) need `witty.socket(op)` of the view bridge.
13. **Types of settings.** `docker.runtime` has a default per system (docker on Linux, local on FreeBSD, host on macOS and Windows); `settings.json` can have one default, `docker`. The player's settings are in layers (server, console, game); the schema gives the person's layer.
14. **Commands (answered).** Every command a page or an item runs is `wittyplay:<name>` and is declared in `screens.json` `commands`, with no `call`, method or path, so the host runs it through the module's `uiCommand` (`POST /v1/ui/commands/{name}`, `witty::Module::command`; `crates/wittyplay/src/api/commands.rs`). Each answers 200 with an Answer: `{refresh: true}` when there is nothing more to say, `errors` by control name for what someone typed that can't be kept (a code that is no game's, a save's name), `go` for where a joined game is played, a Problem for a failure. The 16 that were the server's own catalogue's are declared here now: `room.create`, `room.close`, `room.join`, `room.invite`, `room.leave`, `controller.assign`, `state.save`, `state.load`, `state.rename`, `state.delete`, `online.set`, `online.share`, `online.appear`, `kids.friends`, `screenshot.keep` and `memory.delete`, over the routes `openPlayRoom`, `joinPlay`, `invitePlay`, `actPlay`, `renameGameSave`, `deleteGameSave`, `movePlaySeat`, `leavePlaySeat`, `putOnlineMe`, `putOnlineKidsFriends`, `keepPlayScreenshot` and `deleteGameShot`. The item of a `room.*`, `state.save`, `state.load`, `controller.assign` and `screenshot.keep` command is the play session's ID, of `state.rename`, `state.delete` and `memory.delete` the game's, of `kids.friends` the kid's user ID.
15. **`process.limits`.** The memory and CPU of the process are guesses until a game's runner is measured.

## Checks

- `witty check --strict`: the four fields above are the only errors that don't come from the SDK's age, plus WM1004 for the eight view roots, which exist once `web/` is built into `web/dist/`. Run on a copy without the four fields and the roots, it has no other error or warning.
- `witty screens check --strict` (the `screens` example of `WittyModule` branch `sdk/sdui-0.10`, as the `witty` binary of `sdk/witty-0.10` has no `screens` subcommand yet): no problems. `screens lint`: 0 errors, 4 warnings (the library page is 65 KB drawn with sample data; two shelves have no title; the join code is on no device in sample data).

## Settings pages (2026-12-16)

`settingsPage` became `settingsPages`, as agreed with the module SDK. Its shape is being built on `sdk/sockets`.

- There are three pages, as in the Go: `gaming` (after channels, 10 keywords), `game-metadata` (after metadata, 9 keywords) and `games` (after appearance).
- Every property names its page with `x-witty-page`.
- All of the Go's keywords and placements are kept, so PLAY-264 to 266 are full.
