//! Each source's own number for each console. A console a table leaves out is simply searched by
//! name alone. The console ids are WittyPlay's; ones it doesn't have yet are here so that adding a
//! console doesn't mean coming back to this file. "pc" is a gaming PC's games, which have no ROM to
//! identify and only a name to go on.
//!
//! One of ours can be two of theirs: WittyPlay keeps Game Boy and Game Boy Color together.

/// One console's numbers at each source.
#[derive(Debug, Clone, Copy)]
pub struct PlatformIds {
    /// IGDB's platform ids.
    pub igdb: &'static [i32],
    /// RAWG's.
    pub rawg: &'static [i32],
    /// TheGamesDB's.
    pub tgdb: &'static [i32],
    /// ScreenScraper's.
    pub ss: &'static [i32],
    /// Items a game's "platform" statement points at in Wikidata.
    pub wikidata: &'static [&'static str],
}

const fn p(
    igdb: &'static [i32],
    rawg: &'static [i32],
    tgdb: &'static [i32],
    ss: &'static [i32],
    wikidata: &'static [&'static str],
) -> PlatformIds {
    PlatformIds { igdb, rawg, tgdb, ss, wikidata }
}

/// Every console with numbers at any source.
pub const PLATFORMS: &[(&str, PlatformIds)] = &[
    ("nes", p(&[18, 99, 51], &[49], &[7, 4936], &[3, 106], &["Q172742", "Q491640", "Q135321"])),
    ("snes", p(&[19, 58], &[79], &[6], &[4], &["Q183259"])),
    ("n64", p(&[4], &[83], &[3], &[14], &["Q184839"])),
    ("gc", p(&[21], &[105], &[2], &[13], &["Q182172"])),
    ("wii", p(&[5], &[11], &[9], &[16], &["Q8079"])),
    ("wiiu", p(&[41], &[10], &[38], &[18], &["Q56942"])),
    ("gb", p(&[33, 22], &[26, 43], &[4, 41], &[9, 10], &["Q186437", "Q203992"])),
    ("gba", p(&[24], &[24], &[5], &[12], &["Q188642"])),
    ("nds", p(&[20], &[9], &[8], &[15], &["Q170323"])),
    ("3ds", p(&[37], &[8], &[4912], &[17], &["Q203597"])),
    ("md", p(&[29], &[167], &[18], &[1], &["Q10676"])),
    ("sms", p(&[64], &[74], &[35], &[2], &["Q209868"])),
    ("gg", p(&[35], &[77], &[20], &[21], &["Q751719"])),
    ("segacd", p(&[78], &[119], &[21], &[20], &["Q1047516"])),
    ("32x", p(&[30], &[], &[33], &[19], &["Q1063978"])),
    ("saturn", p(&[32], &[107], &[17], &[22], &["Q200912"])),
    ("dc", p(&[23], &[106], &[16], &[23], &["Q184198"])),
    ("ps1", p(&[7], &[27], &[10], &[57], &["Q10677"])),
    ("ps2", p(&[8], &[15], &[11], &[58], &["Q10680"])),
    ("psp", p(&[38], &[17], &[13], &[61], &["Q170325"])),
    ("ps3", p(&[9], &[16], &[12], &[59], &["Q10683"])),
    ("xbox", p(&[11], &[80], &[14], &[32], &["Q132020"])),
    ("switch", p(&[130], &[7], &[4971], &[225], &["Q19610114"])),
    // Only Wikidata's id was checked (2026-11-11); the other sources' ids for the Switch 2 are left
    // out until someone checks them.
    ("switch2", p(&[], &[], &[], &[], &["Q122761124"])),
    ("pce", p(&[86, 150], &[], &[34, 4955], &[31, 114], &["Q1057377", "Q10854461"])),
    ("a2600", p(&[59], &[23], &[22], &[26], &["Q206261"])),
    ("a5200", p(&[66], &[31], &[26], &[40], &["Q743222"])),
    ("a7800", p(&[60], &[28], &[27], &[41], &["Q753600"])),
    ("lynx", p(&[61], &[46], &[4924], &[28], &["Q753657"])),
    ("jaguar", p(&[62], &[112], &[28], &[27], &["Q650601"])),
    ("ws", p(&[57, 123], &[], &[4925, 4926], &[45, 46], &["Q1065792", "Q1048035"])),
    ("ngp", p(&[119, 120], &[], &[4922, 4923], &[25, 82], &["Q939881", "Q1977455"])),
    ("vb", p(&[87], &[], &[4918], &[11], &["Q164651"])),
    ("neogeo", p(&[80], &[12], &[24], &[142], &["Q1054350", "Q64428080", "Q3338058"])),
    ("arcade", p(&[52], &[], &[23], &[75], &["Q192851"])),
    ("pc", p(&[6, 13], &[4], &[1], &[138, 135], &[])),
    // A game on a gaming PC.
    ("rig", p(&[6, 13], &[4], &[1], &[138, 135], &[])),
];

/// A console's numbers at the sources, if it has any.
pub fn platform(console: &str) -> Option<&'static PlatformIds> {
    PLATFORMS.iter().find(|(c, _)| *c == console).map(|(_, p)| p)
}

/// Says whether we can name this console to sources.
pub fn platform_known(console: &str) -> bool {
    platform(console).is_some()
}

/// Joins numbers with a separator.
pub fn join_ints(v: &[i32], sep: &str) -> String {
    v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(sep)
}
