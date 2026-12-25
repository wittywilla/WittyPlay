// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a person reads before a core or an emulator is downloaded: who makes it, its licence, what that forbids, and
//! that they take it for their own use. The makers are those libretro's core-info files name (MIT licence).

use serde::Serialize;

/// The notice before a download, whole and in its parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Terms {
    /// Who makes it.
    #[serde(rename = "madeBy")]
    pub made_by: String,
    /// Where its source code is.
    pub source: String,
    /// Its licence.
    pub license: String,
    /// What the licence forbids; "" for one that forbids no use.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub forbids: String,
    /// All of it in a few plain sentences, as it is asked.
    pub text: String,
}

/// Core, makers, and where on GitHub its source code is.
const MAKERS: &[(&str, &str, &str)] = &[
    ("azahar", "the Azahar project", "azahar-emu/azahar"),
    ("blastem", "Mike Pavone", "libretro/blastem"),
    ("bsnes", "Near", "libretro/bsnes-libretro"),
    ("bsnes2014_performance", "Near", "libretro/bsnes2014"),
    ("clownmdemu", "Clownacy", "Clownacy/clownmdemu-libretro"),
    ("desmume", "the DeSmuME team", "libretro/desmume"),
    ("dolphin", "the Dolphin team", "libretro/dolphin"),
    ("fceumm", "the FCEU team and CaH4e3", "libretro/libretro-fceumm"),
    ("flycast", "flyinghead", "flyinghead/flycast"),
    ("gambatte", "Sinamas", "libretro/gambatte-libretro"),
    ("gearboy", "Nacho Sanchez", "drhelius/Gearboy"),
    ("gearsystem", "Nacho Sanchez", "drhelius/Gearsystem"),
    ("gpsp", "Exophase", "libretro/gpsp"),
    ("handy", "K. Wilkins", "libretro/libretro-handy"),
    ("mednafen_lynx", "K. Wilkins and the Mednafen team", "libretro/beetle-lynx-libretro"),
    ("mednafen_ngp", "neopop_uk and the Mednafen team", "libretro/beetle-ngp-libretro"),
    ("mednafen_pce", "the Mednafen team", "libretro/beetle-pce-libretro"),
    ("mednafen_pce_fast", "the Mednafen team", "libretro/beetle-pce-fast-libretro"),
    ("mednafen_psx", "the Mednafen team", "libretro/beetle-psx-libretro"),
    ("mednafen_psx_hw", "the Mednafen team", "libretro/beetle-psx-libretro"),
    ("mednafen_supafaust", "the Mednafen team", "libretro/supafaust"),
    ("mednafen_supergrafx", "the Mednafen team", "libretro/beetle-supergrafx-libretro"),
    ("mednafen_vb", "the Mednafen team", "libretro/beetle-vb-libretro"),
    ("mednafen_wswan", "Dox and the Mednafen team", "libretro/beetle-wswan-libretro"),
    ("melonds", "Arisotura", "libretro/melonDS"),
    ("mesen", "Sour", "libretro/Mesen"),
    ("mesen-s", "Sour", "libretro/Mesen-S"),
    ("mgba", "endrift", "libretro/mgba"),
    ("mupen64plus_next", "the Mupen64Plus team, m4xw, gonetz and others", "libretro/mupen64plus-libretro-nx"),
    ("nestopia", "Martin Freij, R. Danbrook and Rupert Carmichael", "libretro/nestopia"),
    ("panda3ds", "the Panda3DS authors", "wheremyfoodat/Panda3DS"),
    ("parallel_n64", "the Mupen64Plus team, Hacktarux and others", "libretro/parallel-n64"),
    ("pcsx2", "the PCSX2 team", "libretro/ps2"),
    ("pcsx_rearmed", "the PCSX team, notaz and Exophase", "libretro/pcsx_rearmed"),
    ("play", "Jean-Philip Desjardins", "jpd002/Play-"),
    ("ppsspp", "Henrik Rydgård and others", "hrydgard/ppsspp"),
    ("prosystem", "Greg Stanton and others", "libretro/prosystem-libretro"),
    ("quicknes", "blargg and kode54", "libretro/QuickNES_Core"),
    ("race", "Judge_, Flavor and others", "libretro/RACE"),
    ("sameboy", "Lior Halphon", "libretro/SameBoy"),
    ("smsplus", "Charles MacDonald and gameblabla", "libretro/smsplus-gx"),
    ("stella", "the Stella team", "stella-emu/stella"),
    ("stella2014", "the Stella team", "libretro/stella2014-libretro"),
    ("swanstation", "stenzek", "libretro/swanstation"),
    ("vba_next", "Forgotten, the VBA-M team and Squarepusher", "libretro/vba-next"),
    ("vbam", "Forgotten and the VBA-M team", "libretro/vbam-libretro"),
];

/// The cores with a part whose own licence forbids commercial use. Angrylion, which draws N64 games without a graphics
/// card, comes under MAME's licence of before 2016. They are never in a package of ours or passed on by us.
const NON_COMMERCIAL_PART: &[&str] = &["mupen64plus_next", "parallel_n64"];

/// The licence shown for a core with such a part.
pub const PART_NON_COMMERCIAL: &str = "GPL-2.0, with a part for non-commercial use only (old MAME license)";

/// Whether a part of the core may not be used commercially.
pub fn non_commercial_part(id: &str) -> bool {
    NON_COMMERCIAL_PART.contains(&id)
}

const OWN_USE: &str = "You download it for your own use. No games come with it: play only games of your own.";

/// The notice for a core WittyPlay offers; none for any other.
pub fn core_terms(id: &str) -> Option<Terms> {
    let core = crate::consoles::core_license(id)?;
    let (_, made_by, at) = MAKERS.iter().find(|m| m.0 == id)?;
    let forbids = if non_commercial_part(id) {
        "The part that draws without a graphics card may not be sold or used for anything commercial."
    } else {
        ""
    };
    let source = format!("https://github.com/{at}");
    Some(terms(&core.name, made_by, source, &core.license, forbids, "It comes straight from the libretro project."))
}

/// The notice for a standalone emulator, which comes from its own project.
pub fn emulator_terms(name: &str, project: &str, license: &str, non_commercial: bool) -> Terms {
    let forbids = if non_commercial { "It may not be sold or used for anything commercial." } else { "" };
    let made_by = if project.is_empty() { "its own project".to_string() } else { format!("its own project ({})", short(project)) };
    terms(name, &made_by, project.into(), license, forbids, "It comes straight from its makers.")
}

fn terms(name: &str, made_by: &str, source: String, license: &str, forbids: &str, from: &str) -> Terms {
    let licensed = if license.trim().is_empty() { "Its license isn't stated.".to_string() } else { format!("License: {license}.") };
    let text = [&format!("{name} is made by {made_by}, not by WittyMediaServer."), from, &licensed, forbids, OWN_USE]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Terms { made_by: made_by.into(), source, license: license.into(), forbids: forbids.into(), text }
}

/// An address as a person reads it.
fn short(url: &str) -> &str {
    let u = url.split_once("://").map_or(url, |x| x.1);
    u.strip_prefix("www.").unwrap_or(u).trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_core_on_offer_says_what_it_is_before_a_download() {
        for core in crate::CONSOLES.iter().flat_map(|c| &c.cores) {
            let t = core_terms(&core.id).unwrap_or_else(|| panic!("{}: nobody is named as its maker", core.id));
            assert!(t.text.contains(&t.made_by) && t.text.contains(&format!("License: {}.", core.license)), "{t:?}");
            assert!(t.text.contains("your own use") && t.text.contains("games of your own"), "{t:?}");
            assert_eq!(!t.forbids.is_empty(), non_commercial_part(&core.id), "{}", core.id);
            assert_eq!(core.license == PART_NON_COMMERCIAL, non_commercial_part(&core.id), "{}", core.id);
        }
        assert!(core_terms("mupen64plus_next").unwrap().text.contains("may not be sold or used for anything commercial"));
        assert_eq!(core_terms("snes9x"), None, "one that isn't offered has no notice");
    }

    #[test]
    fn an_emulator_says_the_same() {
        let t = emulator_terms("Example", "https://www.example.org/", "MIT", false);
        assert_eq!(
            t.text,
            "Example is made by its own project (example.org), not by WittyMediaServer. It comes straight from its makers. License: MIT. \
             You download it for your own use. No games come with it: play only games of your own."
        );
        assert!(emulator_terms("Example", "", "", true).text.contains("isn't stated. It may not be sold"));
    }
}
