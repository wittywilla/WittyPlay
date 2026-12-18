// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's routes, as `api.json` names them. Each group of routes is a file of its own with a
//! `routes()` that this file merges, so groups can be ported side by side.

mod gaming;
pub mod library;

use crate::app::App;
use std::sync::Arc;
use witty::web::{IntoResponse, Response, Router, StatusCode};

/// What a route of this module is given.
pub type AppState = witty::web::State<Arc<App>>;

/// Answers a path no route has. Tests tell it from a route's own 404 by its header.
async fn no_route() -> Response {
    (StatusCode::NOT_FOUND, [("x-wittyplay-no-route", "1")], "no such route").into_response()
}

/// Every route, over the module's state.
pub fn router(app: Arc<App>) -> Router {
    Router::new().merge(gaming::routes()).merge(library::routes()).fallback(no_route).with_state(app)
}

/// The operations served as sockets (`x-witty-socket`), registered with `Module::socket` in
/// `main.rs` rather than in [`router`].
pub const SOCKETS: &[&str] = &[];

/// The `api.json` operations that have no route yet: (method, path, operationId). Each port of a
/// route group takes its lines out; the test `every_operation_has_a_route` keeps this list exact,
/// and it is empty when the port is done.
#[cfg(test)]
pub const PENDING: &[(&str, &str, &str)] = &[
    ("GET", "/consoles/{console}/controls", "getConsoleControls"),
    ("PUT", "/consoles/{console}/controls", "putConsoleControls"),
    ("GET", "/game-controllers", "listGameControllers"),
    ("GET", "/game-profiles", "listGameProfiles"),
    ("POST", "/game-profiles", "createGameProfile"),
    ("GET", "/game-profiles/resolve", "resolveGameProfile"),
    ("GET", "/game-profiles/export", "exportGameProfiles"),
    ("POST", "/game-profiles/import", "importGameProfiles"),
    ("GET", "/game-profiles/{id}", "getGameProfile"),
    ("PUT", "/game-profiles/{id}", "putGameProfile"),
    ("DELETE", "/game-profiles/{id}", "deleteGameProfile"),
    ("POST", "/game-profiles/{id}/copy", "copyGameProfile"),
    ("POST", "/game-profiles/{id}/active", "setActiveGameProfile"),
    ("GET", "/game-background", "getGameBackground"),
    ("PUT", "/game-background", "putGameBackground"),
    ("DELETE", "/game-background", "deleteGameBackground"),
    ("GET", "/game-background/image", "getGameBackgroundImage"),
    ("PUT", "/game-background/image", "putGameBackgroundImage"),
    ("POST", "/games/{id}/prepare", "prepareGame"),
    ("POST", "/games/{id}/play", "playGame"),
    ("POST", "/games/{id}/play/emulator", "playGameEmulator"),
    ("GET", "/games/{id}/saves", "listGameSaves"),
    ("PATCH", "/games/{id}/saves/{slot}", "renameGameSave"),
    ("DELETE", "/games/{id}/saves/{slot}", "deleteGameSave"),
    ("GET", "/games/{id}/saves/{slot}/thumb", "getGameSaveThumb"),
    ("GET", "/games/{id}/saves/{slot}/file", "exportGameSave"),
    ("PUT", "/games/{id}/saves/{slot}/file", "importGameSave"),
    ("GET", "/games/{id}/battery", "exportGameBattery"),
    ("PUT", "/games/{id}/battery", "importGameBattery"),
    ("GET", "/games/{id}/shots/{name}", "getGameShot"),
    ("DELETE", "/games/{id}/shots/{name}", "deleteGameShot"),
    ("GET", "/games/playing", "listGamesPlaying"),
    ("POST", "/play/join", "joinPlay"),
    ("GET", "/play/{sid}", "getPlay"),
    ("DELETE", "/play/{sid}", "stopPlay"),
    ("GET", "/play/{sid}/stream", "openPlayStreamSocket"),
    ("POST", "/play/{sid}/stream", "offerPlayStream"),
    ("POST", "/play/{sid}/action", "actPlay"),
    ("GET", "/play/{sid}/stats", "getPlayStats"),
    ("GET", "/play/{sid}/screenshot", "getPlayScreenshot"),
    ("POST", "/play/{sid}/screenshot", "keepPlayScreenshot"),
    ("POST", "/play/{sid}/invite", "invitePlay"),
    ("POST", "/play/{sid}/room", "openPlayRoom"),
    ("GET", "/play/{sid}/seats", "listPlaySeats"),
    ("PUT", "/play/{sid}/seats/{user}", "movePlaySeat"),
    ("DELETE", "/play/{sid}/seats/{user}", "leavePlaySeat"),
    ("GET", "/docker/status", "getDockerStatus"),
    ("GET", "/docker/diagnostics", "getDockerDiagnostics"),
    ("GET", "/docker/settings", "getDockerSettings"),
    ("PUT", "/docker/settings", "putDockerSettings"),
    ("GET", "/docker/emulators", "listDockerEmulators"),
    ("GET", "/docker/installed", "listDockerInstalled"),
    ("GET", "/docker/emulators/{id}/install", "getDockerEmulatorInstall"),
    ("POST", "/docker/emulators/{id}/install", "installDockerEmulator"),
    ("DELETE", "/docker/emulators/{id}/install", "cancelDockerEmulatorInstall"),
    ("DELETE", "/docker/emulators/{id}", "uninstallDockerEmulator"),
    ("GET", "/docker/emulators/{id}/manual", "getDockerEmulatorManual"),
    ("POST", "/docker/emulators/{id}/manual", "addDockerEmulatorManual"),
    ("GET", "/docker/own", "getDockerOwn"),
    ("PUT", "/docker/own", "putDockerOwn"),
    ("GET", "/docker/emulators/{id}/settings", "getDockerEmulatorSettings"),
    ("PUT", "/docker/emulators/{id}/settings", "putDockerEmulatorSettings"),
    ("GET", "/docker/sessions", "listDockerSessions"),
    ("POST", "/docker/sessions/{sid}/connect", "connectDockerSession"),
    ("POST", "/docker/sessions/{sid}/pause", "pauseDockerSession"),
    ("POST", "/docker/sessions/{sid}/resume", "resumeDockerSession"),
    ("DELETE", "/docker/sessions/{sid}", "stopDockerSession"),
    ("GET", "/kasm/{sid}/{ticket}/{rest...}", "kasmSocket"),
    ("GET", "/games/settings/schema", "getGameSettingsSchema"),
    ("GET", "/games/settings", "getGameSettings"),
    ("PUT", "/games/settings", "putGameSettings"),
    ("POST", "/games/settings/validate", "validateGameSettings"),
    ("GET", "/games/{id}/core-options", "getGameCoreOptions"),
    ("GET", "/games/{id}/cheats", "getGameCheats"),
    ("PUT", "/games/{id}/cheats", "putGameCheats"),
    ("POST", "/games/{id}/cheats/import", "importGameCheats"),
    ("GET", "/games/{id}/patches", "listGamePatches"),
    ("POST", "/games/{id}/patches", "addGamePatch"),
    ("PUT", "/games/{id}/patches/{patch}", "putGamePatch"),
    ("DELETE", "/games/{id}/patches/{patch}", "deleteGamePatch"),
    ("GET", "/game-bezels", "listGameBezels"),
    ("POST", "/game-bezels", "addGameBezel"),
    ("GET", "/game-bezels/{bezel}", "getGameBezel"),
    ("DELETE", "/game-bezels/{bezel}", "deleteGameBezel"),
    ("GET", "/games/online/me", "getOnlineMe"),
    ("PUT", "/games/online/me", "putOnlineMe"),
    ("GET", "/games/online/friends", "listOnlineFriends"),
    ("GET", "/games/online/invites", "listOnlineInvites"),
    ("POST", "/games/online/friends/{user}/invite", "inviteOnlineFriend"),
    ("POST", "/games/online/invites/{id}/accept", "acceptOnlineInvite"),
    ("DELETE", "/games/online/invites/{id}", "dropOnlineInvite"),
    ("GET", "/games/online/kids/{user}", "getOnlineKidsFriends"),
    ("PUT", "/games/online/kids/{user}", "putOnlineKidsFriends"),
    ("GET", "/games/consoles", "listGameConsoles"),
    ("GET", "/games/modes", "listGameModes"),
    ("GET", "/games/{id}/emulators", "listGameEmulators"),
    ("GET", "/gaming", "getGaming"),
    ("GET", "/gaming/settings", "getGamingSettings"),
    ("PUT", "/gaming/settings", "putGamingSettings"),
    ("GET", "/gaming/profiles", "listPerformanceProfiles"),
    ("PUT", "/gaming/profiles/{id}", "putPerformanceProfile"),
    ("GET", "/gaming/cores/{id}/install", "getCoreInstall"),
    ("POST", "/gaming/cores/{id}/install", "installCore"),
    ("DELETE", "/gaming/cores/{id}", "removeCore"),
    ("DELETE", "/gaming/unpacked", "clearUnpacked"),
    ("GET", "/gaming/consoles/{console}/core", "getConsoleCore"),
    ("PUT", "/gaming/consoles/{console}/core", "putConsoleCore"),
    ("GET", "/gaming/games/{id}/core", "getGameCore"),
    ("PUT", "/gaming/games/{id}/core", "putGameCore"),
    ("GET", "/gaming/custom", "getCustomCores"),
    ("PUT", "/gaming/custom/enabled", "putCustomEnabled"),
    ("POST", "/gaming/custom/staged/upload", "stageCustomUpload"),
    ("POST", "/gaming/custom/staged/url", "stageCustomUrl"),
    ("POST", "/gaming/custom/staged/placed", "stageCustomPlaced"),
    ("POST", "/gaming/custom/staged/{token}/approve", "approveCustomStaged"),
    ("DELETE", "/gaming/custom/staged/{token}", "cancelCustomStaged"),
    ("PUT", "/gaming/custom/cores/{id}", "putCustomCore"),
    ("DELETE", "/gaming/custom/cores/{id}", "deleteCustomCore"),
    ("POST", "/gaming/custom/cores/{id}/reapprove", "reapproveCustomCore"),
    ("POST", "/gaming/custom/cores/{id}/rollback", "rollbackCustomCore"),
    ("POST", "/gaming/custom/cores/{id}/files", "addCustomCoreFiles"),
    ("POST", "/gaming/custom/consoles", "createCustomConsole"),
    ("PUT", "/gaming/custom/consoles/{id}", "putCustomConsole"),
    ("DELETE", "/gaming/custom/consoles/{id}", "deleteCustomConsole"),
    ("GET", "/games/home", "getGamesHome"),
    ("GET", "/games/{id}/check", "checkGame"),
    ("POST", "/setup/games", "setupGames"),
    ("GET", "/convert/counts", "getSetupConvertCounts"),
    ("POST", "/convert", "startSetupConvert"),
    ("GET", "/games/wittyplay/convert", "getConvertCounts"),
    ("POST", "/games/wittyplay/convert", "startConvert"),
    ("DELETE", "/games/wittyplay/convert", "stopConvert"),
    ("GET", "/games/wittyplay/convert/status", "getConvertStatus"),
    ("GET", "/games/{id}/wittyplay", "getGameSidecar"),
    ("PUT", "/games/{id}/wittyplay", "putGameSidecar"),
    ("GET", "/games/{id}/wittyplay/picture", "getGameSidecarPicture"),
    ("GET", "/games/{id}/wittyplay/download", "downloadGameSidecar"),
    ("POST", "/games/{id}/wittyplay/import", "importGameSidecar"),
    ("POST", "/games/{id}/wittyplay/writeout", "writeoutGameSidecar"),
    ("GET", "/games/console-photos", "getConsolePhotos"),
    ("PUT", "/games/console-photos", "putConsolePhotos"),
    ("GET", "/console-photos/{id}", "getConsolePhoto"),
    ("GET", "/console-photos/{id}/image", "getConsolePhotoImage"),
    ("PUT", "/console-photos/{id}/variant", "putConsolePhotoVariant"),
    ("GET", "/items/{id}/achievements", "getItemAchievements"),
    ("GET", "/items/{id}/achievements/badge/{badge}", "getItemAchievementBadge"),
];

#[cfg(test)]
mod tests;
