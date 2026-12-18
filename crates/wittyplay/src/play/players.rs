// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How many players a console takes, for a room's seats (the controller ports of Go's `consoleTraitsTable`,
//! api/consoles.go). A console the table doesn't have takes 0: its seats are left to the game.

/// The controller ports of each console that has an entry in the traits table.
const PORTS: &[(&str, i64)] = &[
    ("a2600", 2),
    ("a7800", 2),
    ("nes", 2),
    ("sms", 2),
    ("snes", 2),
    ("md", 2),
    ("pce", 2),
    ("gb", 1),
    ("gba", 1),
    ("gg", 1),
    ("lynx", 1),
    ("ws", 1),
    ("ngp", 1),
    ("vb", 1),
    ("n64", 4),
    ("ps1", 2),
    ("dc", 4),
    ("ps2", 2),
    ("psp", 1),
    ("nds", 1),
    ("3ds", 1),
    ("gc", 4),
    ("wii", 4),
    ("wiiu", 1),
    ("ps3", 2),
    ("xbox", 4),
    ("switch", 1),
    ("switch2", 1),
];

/// How many players a console takes (Go's `consolePlayers`).
pub fn console_players(console: &str) -> i64 {
    PORTS.iter().find(|(id, _)| *id == console).map_or(0, |(_, n)| *n)
}

#[cfg(test)]
mod tests {
    use super::console_players;

    /// A console in the table takes its ports; any other takes none.
    #[test]
    fn players_by_console() {
        assert_eq!(console_players("snes"), 2);
        assert_eq!(console_players("n64"), 4);
        assert_eq!(console_players("gb"), 1);
        assert_eq!(console_players("nothing"), 0);
    }
}
