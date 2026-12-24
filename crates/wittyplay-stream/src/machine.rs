// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the system asks for around games: the encoders' priority, long paths, and this process's
//! own priority while games play.

/// Extra process creation flags for an encoder (above-normal priority on Windows, so a frame
/// waiting for it is not a frame late), and hiding its window.
pub fn encoder_flags() -> u32 {
    if cfg!(windows) { 0x0800_0000 | 0x0000_8000 } else { 0 }
}

/// Says when Windows can't run a core from where it is: a new process can't start in a folder with
/// a path of 248 characters or more, and a library can't load from a path of 260 or more. "" when
/// there is nothing to say.
pub fn path_too_long(folder: &str, file: &str) -> String {
    if !cfg!(windows) || (folder.len() < 248 && file.len() < 260) {
        return String::new();
    }
    "The server's data folder is in too deep a folder for Windows to run a core from it. Move it somewhere with a shorter path.".into()
}

/// Told how many games are playing now (Windows raises this process's priority while any is).
pub fn games_playing(n: usize) {
    wittyplay_hostsandbox::games_playing(n);
}
