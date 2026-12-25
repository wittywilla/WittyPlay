// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The consoles a game library can hold and how to tell which console a file belongs to.
//!
//! This crate has no dependency on anything that runs or streams a game, so the server's scanner
//! can use it without pulling in anything heavy.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::paths;

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// A libretro core we can point at. Licences are from the core-info files libretro publishes under
/// the MIT licence. Cores whose whole licence is non-commercial are never in this table, so they are
/// never offered for download; for those with one such part, see [`crate::terms`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Core {
    /// The file name without `_libretro` and its extension.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its licence: an SPDX expression, or words where a part of it has terms of its own.
    pub license: String,
}

/// A file a core may want, named so people can supply their own. Nothing here ever downloads or
/// links to one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bios {
    /// File name, which may include folders such as `dc/dc_boot.bin`.
    pub file: String,
    /// What it is for.
    #[serde(rename = "for")]
    pub for_: String,
    /// Whether the console can't be played without it.
    pub required: bool,
}

/// One console a library can hold.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Console {
    /// Id, such as `snes`.
    pub id: String,
    /// Full name.
    pub name: String,
    /// Short name.
    pub short: String,
    /// Extensions only this console uses; a file with one can be sorted by extension alone.
    pub extensions: Vec<String>,
    /// Shared extensions are valid here, but other consoles use them too, so they need a console
    /// library or a folder name to be sure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
    /// Folder names that mean this console, written without spaces or punctuation (see
    /// [`normalise`]). Not part of its JSON.
    #[serde(skip)]
    pub aliases: Vec<String>,
    /// Its cores; the first is the default.
    pub cores: Vec<Core>,
    /// The standalone emulators in the emulator list that play this console, by id. A console with
    /// no core is played only by one of these, or by an administrator's own emulator program.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emulators: Vec<String>,
    /// Files its cores may want.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bios: Vec<Bios>,
    /// When set, says why games for this console can be listed but not played yet.
    #[serde(default, skip_serializing_if = "is_default")]
    pub unavailable: String,
    /// Hidden consoles are for testing and never shown to people. Not part of its JSON.
    #[serde(skip)]
    pub hidden: bool,
    /// On a custom console, a console whose controller to copy.
    #[serde(rename = "padLike", default, skip_serializing_if = "is_default")]
    pub pad_like: String,
}

/// The console of the built-in test core, shown only when testing.
pub const TEST_CONSOLE: &str = "wittytest";

/// The BIOS file Satellaview games need.
pub const SATELLAVIEW_BIOS: &str = "BS-X.bin";

type CoreRow = (&'static str, &'static str, &'static str);
type BiosRow = (&'static str, &'static str, bool);

#[allow(clippy::too_many_arguments)]
fn console(
    id: &str,
    name: &str,
    short: &str,
    extensions: &[&str],
    shared: &[&str],
    aliases: &[&str],
    cores: &[CoreRow],
    emulators: &[&str],
    bios: &[BiosRow],
) -> Console {
    let strings = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    Console {
        id: id.into(),
        name: name.into(),
        short: short.into(),
        extensions: strings(extensions),
        shared: strings(shared),
        aliases: strings(aliases),
        cores: cores.iter().map(|&(id, name, license)| Core { id: id.into(), name: name.into(), license: license.into() }).collect(),
        emulators: strings(emulators),
        bios: bios.iter().map(|&(file, for_, required)| Bios { file: file.into(), for_: for_.into(), required }).collect(),
        unavailable: String::new(),
        hidden: false,
        pad_like: String::new(),
    }
}

/// Every console, in the order the add-library flow lists them.
pub static CONSOLES: LazyLock<Vec<Console>> = LazyLock::new(|| {
    let mut test = console(TEST_CONSOLE, "WittyPlay test console", "Test", &[".wittytest"], &[], &["wittytest"], &[], &[], &[]);
    test.hidden = true;
    vec![
        console(
            "nes",
            "Nintendo Entertainment System",
            "NES",
            &[".nes", ".fds", ".unf", ".unif"],
            &[],
            &["nes", "famicom", "nintendoentertainmentsystem", "nintendonintendoentertainmentsystem", "fc", "famicomdisksystem", "fds"],
            &[
                ("fceumm", "FCEUmm", "GPL-2.0"),
                ("nestopia", "Nestopia UE", "GPL-2.0"),
                ("mesen", "Mesen", "GPL-3.0"),
                ("quicknes", "QuickNES", "LGPL-2.1-or-later"),
            ],
            &[],
            &[("disksys.rom", "Famicom Disk System games", false)],
        ),
        console(
            "snes",
            "Super Nintendo",
            "SNES",
            &[".sfc", ".smc", ".fig", ".swc", ".bs", ".gd3", ".gd7", ".dx2", ".bsx"],
            &[],
            &[
                "snes",
                "sfc",
                "supernintendo",
                "superfamicom",
                "supernes",
                "nintendosupernintendoentertainmentsystem",
                "supernintendoentertainmentsystem",
            ],
            &[
                ("mednafen_supafaust", "Beetle Supafaust", "GPL-2.0-or-later"),
                ("bsnes2014_performance", "bsnes 2014 Performance", "GPL-3.0"),
                ("mesen-s", "Mesen-S", "GPL-3.0"),
                ("bsnes", "bsnes", "GPL-3.0"),
            ],
            &[],
            &[(SATELLAVIEW_BIOS, "Satellaview games in .bs files, on Mesen-S; nothing else needs it", false)],
        ),
        console(
            "gb",
            "Game Boy and Game Boy Color",
            "Game Boy",
            &[".gb", ".gbc", ".dmg", ".cgb", ".sgb"],
            &[],
            &["gb", "gbc", "gameboy", "gameboycolor", "gameboycolour", "nintendogameboy", "nintendogameboycolor"],
            &[
                ("gambatte", "Gambatte", "GPL-2.0"),
                ("sameboy", "SameBoy", "MIT"),
                ("mgba", "mGBA", "MPL-2.0"),
                ("gearboy", "Gearboy", "GPL-3.0"),
            ],
            &[],
            &[],
        ),
        console(
            "gba",
            "Game Boy Advance",
            "GBA",
            &[".gba"],
            &[],
            &["gba", "gameboyadvance", "nintendogameboyadvance"],
            &[("mgba", "mGBA", "MPL-2.0"), ("vba_next", "VBA Next", "GPL-2.0"), ("vbam", "VBA-M", "GPL-2.0"), ("gpsp", "gpSP", "GPL-2.0")],
            &[],
            &[("gba_bios.bin", "better accuracy; games run without it", false)],
        ),
        console(
            "md",
            "Sega Mega Drive / Genesis",
            "Mega Drive",
            &[".md", ".gen", ".smd", ".68k", ".sgd"],
            &[".bin"],
            &["md", "genesis", "megadrive", "segagenesis", "segamegadrive", "segamegadrivegenesis"],
            &[("blastem", "BlastEm", "GPL-3.0"), ("clownmdemu", "ClownMDEmu", "AGPL-3.0")],
            &[],
            &[],
        ),
        console(
            "sms",
            "Sega Master System",
            "Master System",
            &[".sms"],
            &[],
            &["sms", "mastersystem", "segamastersystem", "segamastersystemmarkiii", "markiii"],
            &[("gearsystem", "Gearsystem", "GPL-3.0"), ("smsplus", "SMS Plus GX", "GPL-2.0")],
            &[],
            &[],
        ),
        console(
            "gg",
            "Sega Game Gear",
            "Game Gear",
            &[".gg"],
            &[],
            &["gg", "gamegear", "segagamegear"],
            &[("gearsystem", "Gearsystem", "GPL-3.0"), ("smsplus", "SMS Plus GX", "GPL-2.0")],
            &[],
            &[],
        ),
        console(
            "ps1",
            "Sony PlayStation",
            "PlayStation",
            &[".pbp"],
            &[".cue", ".chd", ".m3u", ".iso", ".img", ".toc", ".ccd", ".bin"],
            &["ps1", "psx", "psone", "playstation", "playstation1", "sonyplaystation"],
            &[
                ("pcsx_rearmed", "PCSX ReARMed", "GPL-2.0"),
                ("mednafen_psx", "Beetle PSX", "GPL-2.0"),
                ("swanstation", "SwanStation (graphics card)", "GPL-3.0"),
                ("mednafen_psx_hw", "Beetle PSX HW (graphics card)", "GPL-2.0"),
            ],
            &[],
            &[
                ("scph5501.bin", "US consoles; PCSX ReARMed runs most games without one", false),
                ("scph5500.bin", "Japanese consoles", false),
                ("scph5502.bin", "European consoles", false),
            ],
        ),
        console(
            "pce",
            "PC Engine / TurboGrafx-16",
            "PC Engine",
            &[".pce"],
            &[".cue", ".chd", ".ccd", ".toc", ".m3u"],
            &["pce", "pcengine", "turbografx16", "turbografx", "tg16", "necpcenginetg16", "pcenginecd"],
            &[
                ("mednafen_pce_fast", "Beetle PCE Fast", "GPL-2.0"),
                ("mednafen_pce", "Beetle PCE", "GPL-2.0"),
                ("mednafen_supergrafx", "Beetle SuperGrafx", "GPL-2.0"),
            ],
            &[],
            &[("syscard3.pce", "CD games", false)],
        ),
        console(
            "a2600",
            "Atari 2600",
            "Atari 2600",
            &[".a26"],
            &[".bin"],
            &["a2600", "atari2600", "2600", "atari"],
            &[("stella2014", "Stella 2014", "GPL-2.0"), ("stella", "Stella", "GPL-2.0")],
            &[],
            &[],
        ),
        console(
            "a7800",
            "Atari 7800",
            "Atari 7800",
            &[".a78"],
            &[".bin"],
            &["a7800", "atari7800", "7800"],
            &[("prosystem", "ProSystem", "GPL-2.0")],
            &[],
            &[("7800 BIOS (U).rom", "the Atari start-up screen; optional", false)],
        ),
        console(
            "lynx",
            "Atari Lynx",
            "Lynx",
            &[".lnx", ".lyx"],
            &[],
            &["lynx", "atarilynx"],
            &[("handy", "Handy", "Zlib"), ("mednafen_lynx", "Beetle Lynx", "GPL-2.0 AND Zlib")],
            &[],
            &[("lynxboot.img", "most games need it", false)],
        ),
        console(
            "ws",
            "WonderSwan and WonderSwan Color",
            "WonderSwan",
            &[".ws", ".wsc", ".pc2"],
            &[],
            &["ws", "wsc", "wonderswan", "wonderswancolor", "bandaiwonderswan"],
            &[("mednafen_wswan", "Beetle WonderSwan", "GPL-2.0")],
            &[],
            &[],
        ),
        console(
            "ngp",
            "Neo Geo Pocket and Color",
            "Neo Geo Pocket",
            &[".ngp", ".ngc", ".ngpc", ".npc"],
            &[],
            &["ngp", "ngpc", "neogeopocket", "neogeopocketcolor", "snkneogeopocket"],
            &[("mednafen_ngp", "Beetle NeoPop", "GPL-2.0"), ("race", "RACE", "GPL-2.0")],
            &[],
            &[],
        ),
        console(
            "vb",
            "Virtual Boy",
            "Virtual Boy",
            &[".vb", ".vboy"],
            &[],
            &["vb", "virtualboy", "nintendovirtualboy"],
            &[("mednafen_vb", "Beetle VB", "GPL-2.0")],
            &[],
            &[],
        ),
        console(
            "n64",
            "Nintendo 64",
            "N64",
            &[".n64", ".z64", ".v64"],
            &[],
            &["n64", "nintendo64"],
            &[
                ("mupen64plus_next", "Mupen64Plus-Next", crate::terms::PART_NON_COMMERCIAL),
                ("parallel_n64", "ParaLLEl N64", crate::terms::PART_NON_COMMERCIAL),
            ],
            &[],
            &[],
        ),
        console(
            "nds",
            "Nintendo DS",
            "DS",
            &[".nds"],
            &[],
            &["nds", "ds", "nintendods"],
            &[("melonds", "melonDS", "GPL-3.0"), ("desmume", "DeSmuME", "GPL-2.0")],
            &[],
            &[
                ("bios7.bin", "melonDS: better accuracy; games run without it", false),
                ("bios9.bin", "melonDS: better accuracy; games run without it", false),
                ("firmware.bin", "melonDS: the DS's own start-up menu", false),
            ],
        ),
        console(
            "3ds",
            "Nintendo 3DS",
            "3DS",
            &[".3ds", ".3dsx", ".cci", ".cxi", ".cia", ".zcci", ".zcxi", ".z3dsx", ".bcci", ".bcxi"],
            &[".app", ".elf", ".axf"],
            &["3ds", "n3ds", "nintendo3ds"],
            &[("azahar", "Azahar", "GPL-3.0-or-later"), ("panda3ds", "Panda3DS", "GPL-3.0")],
            &[],
            &[],
        ),
        console(
            "ps2",
            "Sony PlayStation 2",
            "PS2",
            &[],
            &[".iso", ".bin", ".cue", ".chd", ".cso", ".zso", ".ciso", ".gz", ".img", ".mdf", ".nrg", ".m3u"],
            &["ps2", "playstation2", "sonyplaystation2", "pstwo"],
            &[("pcsx2", "LRPS2 (PCSX2)", "GPL-3.0"), ("play", "Play!", "BSD-2-Clause")],
            &[],
            &[("scph39001.bin", "LRPS2 needs one BIOS from a PlayStation 2 you own, and any region will do; Play! runs without one", true)],
        ),
        console(
            "psp",
            "PlayStation Portable",
            "PSP",
            &[".cso"],
            &[".iso", ".pbp", ".chd"],
            &["psp", "playstationportable", "sonyplaystationportable"],
            &[("ppsspp", "PPSSPP", "GPL-2.0")],
            &[],
            &[],
        ),
        console(
            "dc",
            "Sega Dreamcast",
            "Dreamcast",
            &[".gdi", ".cdi"],
            &[".chd", ".cue", ".m3u"],
            &["dc", "dreamcast", "segadreamcast"],
            &[("flycast", "Flycast", "GPL-2.0")],
            &[],
            &[
                ("dc/dc_boot.bin", "better compatibility; most games run without it", false),
                ("dc/dc_flash.bin", "the console's settings", false),
            ],
        ),
        // The consoles below are played by Dolphin's libretro core where libretro publishes one, and
        // otherwise by a standalone emulator: `emulators` names those in the emulator list that play
        // it. A disc's own header says which of GameCube and Wii it is, so the containers both use
        // are shared.
        console(
            "gc",
            "Nintendo GameCube",
            "GameCube",
            &[".gcm", ".tgc"],
            &[".iso", ".gcz", ".rvz", ".wia", ".ciso", ".dol", ".elf", ".m3u"],
            &["gc", "gcn", "ngc", "gamecube", "nintendogamecube"],
            &[("dolphin", "Dolphin", "GPL-2.0-or-later")],
            &["dolphin"],
            &[("dolphin-emu/Sys/GC/USA/IPL.bin", "the GameCube's own start-up animation; games run without it", false)],
        ),
        console(
            "wii",
            "Nintendo Wii",
            "Wii",
            &[".wbfs"],
            &[".iso", ".gcz", ".rvz", ".wia", ".ciso", ".dol", ".elf", ".wad", ".m3u"],
            &["wii", "nintendowii"],
            &[("dolphin", "Dolphin", "GPL-2.0-or-later")],
            &["dolphin"],
            &[],
        ),
        // Folder dumps are listed by their one file every dump has: a Wii U game's code/*.rpx, a
        // PlayStation 3 disc's PS3_DISC.SFB.
        console(
            "wiiu",
            "Nintendo Wii U",
            "Wii U",
            &[".wux", ".wud", ".wua", ".rpx"],
            &[],
            &["wiiu", "nintendowiiu"],
            &[],
            &["cemu"],
            &[("keys.txt", "Cemu: the disc keys of games you own, to read .wud and .wux images", false)],
        ),
        console(
            "ps3",
            "Sony PlayStation 3",
            "PS3",
            &[".sfb"],
            &[".iso", ".pkg"],
            &["ps3", "playstation3", "sonyplaystation3"],
            &[],
            &["rpcs3"],
            &[("PS3UPDAT.PUP", "RPCS3: the PlayStation 3's system software, which RPCS3 installs before any game starts", true)],
        ),
        console(
            "xbox",
            "Microsoft Xbox",
            "Xbox",
            &[".xiso", ".xbe"],
            &[".iso"],
            &["xbox", "microsoftxbox", "originalxbox", "xboxoriginal"],
            &[],
            &["xemu"],
            &[
                ("mcpx_1.0.bin", "xemu: the boot ROM from an Xbox you own", true),
                ("Complex_4627.bin", "xemu: the Xbox's BIOS, from an Xbox you own", true),
                ("xbox_hdd.qcow2", "xemu: the Xbox's hard disk image", true),
            ],
        ),
        // The Switch and the Switch 2 are played only by an emulator an administrator installs
        // themselves: WittyPlay never downloads one. Their keys and firmware are the owner's, from
        // their own console.
        console(
            "switch",
            "Nintendo Switch",
            "Switch",
            &[".nsp", ".xci", ".nsz", ".xcz", ".nro"],
            &[],
            &["switch", "nintendoswitch", "ns", "nx"],
            &[],
            &["ryujinx", "lichii"],
            &[
                ("prod.keys", "the keys from a Switch you own, which a Switch emulator needs", true),
                ("title.keys", "the title keys of games you own, for some games", false),
            ],
        ),
        // A Switch 2 game's file can't be told from a Switch game's by its bytes alone, so a Switch 2
        // game is known by its folder or its library. `.nup` is Lichii's own package of a game.
        console(
            "switch2",
            "Nintendo Switch 2",
            "Switch 2",
            &[".nup"],
            &[".xci", ".nsp", ".nsz", ".xcz"],
            &["switch2", "nintendoswitch2", "ns2", "nx2"],
            &[],
            &["lichii"],
            &[("prod.keys", "the keys from a Switch 2 you own, which a Switch 2 emulator needs", true)],
        ),
        test,
    ]
});

static PUBLISHED: RwLock<Option<Arc<Vec<Console>>>> = RwLock::new(None);

/// Replaces the custom consoles. The published list is the table followed by these, swapped whole
/// so a scan on another thread sees one list or the other.
pub fn set_custom_consoles(list: &[Console]) {
    let mut all: Vec<Console> = CONSOLES.clone();
    all.extend_from_slice(list);
    *PUBLISHED.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(all));
}

/// Every console, the table's first.
pub fn all() -> Arc<Vec<Console>> {
    if let Some(p) = PUBLISHED.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return p.clone();
    }
    static TABLE: LazyLock<Arc<Vec<Console>>> = LazyLock::new(|| Arc::new(CONSOLES.clone()));
    TABLE.clone()
}

/// The custom consoles now in use.
pub fn custom_consoles() -> Vec<Console> {
    all()[CONSOLES.len()..].to_vec()
}

/// Finds a console.
pub fn by_id(id: &str) -> Option<Console> {
    all().iter().find(|c| c.id == id).cloned()
}

/// The Library console value for one folder of many consoles.
pub const AUTO: &str = "auto";

/// Says whether a library may be set to this console.
pub fn valid_library_console(id: &str, testing: bool) -> bool {
    if id == AUTO {
        return true;
    }
    by_id(id).is_some_and(|c| !c.hidden || testing)
}

impl Console {
    /// Reports whether a file extension (lower case, with the dot) belongs to this console, by
    /// itself or as a shared one.
    pub fn accepts(&self, ext: &str) -> bool {
        contains(&self.extensions, ext) || contains(&self.shared, ext)
    }
}

pub(crate) fn contains(list: &[String], s: &str) -> bool {
    list.iter().any(|x| x == s)
}

/// Makes a folder name comparable: "Sega - Mega Drive!" becomes "segamegadrive".
pub fn normalise(s: &str) -> String {
    s.to_lowercase().chars().filter(|r| r.is_ascii_lowercase() || r.is_ascii_digit()).collect()
}

/// Archives can hold any console's games, so an extension says nothing about them.
fn is_archive_ext(ext: &str) -> bool {
    matches!(
        ext,
        ".zip" | ".7z" | ".rar" | ".tar" | ".gz" | ".tgz" | ".bz2" | ".tbz" | ".tbz2" | ".xz" | ".txz" | ".zst" | ".tzst" | ".001"
    )
}

/// Sorts a file into a console, for a library holding many. The folders between the library's root
/// and the file come first, nearest first, since they are what the owner chose; after that, an
/// extension only one console uses. It returns "" when nothing is sure.
pub fn detect(rel_path: &str) -> String {
    let rel = if cfg!(windows) { rel_path.replace('\\', "/") } else { rel_path.to_string() };
    let ext = paths::ext(rel_path).to_lowercase();
    let mut dir = paths::dir(&rel);
    let all = all();
    while dir != "." && dir != "/" && !dir.is_empty() {
        for name in folder_names(&paths::base(&dir)) {
            for c in all.iter() {
                if !c.hidden && contains(&c.aliases, &name) && (c.accepts(&ext) || is_archive_ext(&ext)) {
                    return c.id.clone();
                }
            }
        }
        dir = paths::dir(&dir);
    }
    by_extension(&ext)
}

/// What a folder's name might mean, most exact first: "Super Nintendo (SNES)" is the whole of
/// that, and also "Super Nintendo", and also "SNES".
fn folder_names(folder: &str) -> Vec<String> {
    let mut names = vec![normalise(folder)];
    if let Some((before, rest)) = folder.split_once('(') {
        let inner = rest.split_once(')').map_or(rest, |(i, _)| i);
        names.push(normalise(before));
        names.push(normalise(inner));
    }
    names
}

/// Says whether any console uses an extension.
pub fn known_extension(ext: &str) -> bool {
    all().iter().any(|c| c.accepts(ext))
}

/// The one console that uses an extension, or "" for none or several.
pub fn by_extension(ext: &str) -> String {
    all().iter().find(|c| contains(&c.extensions, ext)).map(|c| c.id.clone()).unwrap_or_default()
}

/// Looks up a core we know about, for showing beside one an administrator placed in the folder
/// themselves.
pub fn core_license(id: &str) -> Option<Core> {
    for c in CONSOLES.iter() {
        if let Some(core) = c.cores.iter().find(|core| core.id == id) {
            return Some(core.clone());
        }
    }
    NON_COMMERCIAL.get(id).map(|lic| Core { id: id.into(), name: id.into(), license: (*lic).into() })
}

/// Well-known cores with licences that forbid commercial use. They are never offered, but if an
/// administrator supplies one it should be labelled for what it is.
pub(crate) static NON_COMMERCIAL: LazyLock<BTreeMap<&'static str, &'static str>> = LazyLock::new(|| {
    [
        "snes9x",
        "snes9x2010",
        "snes9x2005",
        "snes9x2002",
        "genesis_plus_gx",
        "picodrive",
        "fbneo",
        "fbalpha2012",
        "mame2003",
        "mame2003_plus",
        "mame2010",
        "mame2000",
    ]
    .into_iter()
    .map(|k| (k, "Non-commercial"))
    .collect()
});

/// Says whether a core's licence forbids commercial use, as far as this table knows.
pub fn is_non_commercial(id: &str) -> bool {
    NON_COMMERCIAL.contains_key(id)
}

/// Says whether a core's own name for itself is one of the cores whose licence forbids commercial
/// use. A file can be called anything, so what it reports gets looked at as well as what it's
/// called.
pub fn non_commercial_name(name: &str) -> bool {
    let n = normalise(name);
    if n.is_empty() {
        return false;
    }
    if NON_COMMERCIAL.keys().any(|id| normalise(id) == n) {
        return true;
    }
    matches!(n.as_str(), "finalburnneo" | "fbalpha" | "finalburnalpha")
        || n.starts_with("snes9x")
        || n.starts_with("mame2000")
        || n.starts_with("mame2003")
        || n.starts_with("mame2010")
}

/// Says whether licence text forbids commercial use.
pub fn non_commercial_license(text: &str) -> bool {
    let n = normalise(text);
    n.contains("noncommercial") || n.contains("notforcommercial") || n.contains("ccbync")
}
