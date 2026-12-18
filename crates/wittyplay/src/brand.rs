// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the brand logos and console photos share: the names a console's logo is found by, and
//! where the administrator's agreement to each is kept (Go's gamelogos.go and consolephotos.go).

use rusqlite::OptionalExtension;
use wittyplay_store::Db;

/// The setting that holds the version of the warning an administrator agreed to.
pub const CFG_BRAND_LOGOS: &str = "brandLogos";
/// When they agreed (seconds).
pub const CFG_BRAND_LOGOS_AT: &str = "brandLogosAt";
/// The version of the warning.
pub const BRAND_LOGOS_VERSION: &str = "1";

/// The names logos are looked for by, for the consoles whose own name isn't what a logo is filed
/// under.
const LOGO_NAMES: &[(&str, &str)] = &[
    ("nes", "Nintendo Entertainment System"),
    ("snes", "Super Nintendo Entertainment System"),
    ("gb", "Game Boy"),
    ("gba", "Game Boy Advance"),
    ("md", "Sega Genesis"),
    ("sms", "Master System"),
    ("gg", "Game Gear"),
    ("ps1", "PlayStation"),
    ("ps2", "PlayStation 2"),
    ("psp", "PlayStation Portable"),
    ("pce", "TurboGrafx-16"),
    ("a2600", "Atari 2600"),
    ("a7800", "Atari 7800"),
    ("lynx", "Atari Lynx"),
    ("ws", "WonderSwan"),
    ("ngp", "Neo Geo Pocket"),
    ("vb", "Virtual Boy"),
    ("n64", "Nintendo 64"),
    ("nds", "Nintendo DS"),
    ("3ds", "Nintendo 3DS"),
    ("dc", "Dreamcast"),
];

/// The name to ask the logo service for, kind "console": the usual name of a console id, or `name`.
pub fn console_logo_name(id: &str, name: &str) -> String {
    LOGO_NAMES.iter().find(|(i, _)| *i == id).map_or(name, |(_, n)| n).to_string()
}

/// The name of the console with this id, as logos are asked for it ("" when there is none).
pub fn console_logo_name_of(id: &str) -> String {
    match wittyplay_core::by_id(id) {
        Some(c) => console_logo_name(&c.id, &c.name),
        None => LOGO_NAMES.iter().find(|(i, _)| *i == id).map(|(_, n)| n.to_string()).unwrap_or_default(),
    }
}

/// Every console WittyPlay shows, by id, with the name its logo is found by (Go's brandLogoConsoles).
pub fn brand_logo_consoles() -> std::collections::BTreeMap<String, String> {
    wittyplay_core::all().iter().filter(|c| !c.hidden).map(|c| (c.id.clone(), console_logo_name(&c.id, &c.name))).collect()
}

/// Reads a module setting (a JSON string) straight from the table, for code with no app at hand.
pub fn config_text(db: &Db, key: &str) -> Option<String> {
    let raw: Option<String> =
        db.lock().query_row("SELECT value FROM wittyplay_config WHERE key = ?", [key], |r| r.get(0)).optional().ok()?;
    serde_json::from_str::<String>(&raw?).ok()
}

/// Says the administrator's agreement to brand logos stands.
pub fn logos_agreed(db: &Db) -> bool {
    config_text(db, CFG_BRAND_LOGOS).as_deref() == Some(BRAND_LOGOS_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A console is looked for by its usual name, or its own.
    #[test]
    fn logo_names() {
        assert_eq!(console_logo_name("snes", "SNES"), "Super Nintendo Entertainment System");
        assert_eq!(console_logo_name("xyz", "Xyz Box"), "Xyz Box");
        assert!(brand_logo_consoles().contains_key("nes"));
    }
}
