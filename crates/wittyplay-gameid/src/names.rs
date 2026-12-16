// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a name can say. These are weaker evidence than a file's bytes, but they're what sets of cartridges have
//! to go on inside an archive, and what tells a BIOS from a game when both have good headers.
//!
//! The patterns keep the ASCII-only meaning of `\b` and `\s` the original had.

use std::sync::LazyLock;

use regex::Regex;

use crate::Kind;

/// Compiles a pattern that's part of this crate.
fn re(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("pattern {p}: {e}"))
}

/// ASCII word boundary.
const B: &str = r"(?-u:\b)";

// Written in capitals on purpose: there are games with Bios in their names.
static BIOS_NAME: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"{B}BIOS{B}|^\[BIOS\]|(?i)^(?:scph[-_ ]?[0-9]+|dc_boot|dc_flash|gba_bios|bios[79]|syscard[0-9]|disksys|lynxboot|dmg_boot|cgb_boot|sgb[0-9]?_boot|firmware){B}"
    ))
});
// Devices and test carts.
static UTILITY_NAME: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i){B}(?:test (?:program|cartridge|cassette|rom|kit)|diagnostics?|copier|game genie|action replay|game ?shark|xploder|x-terminator|x-band modem|nintendo power menu|menu program|dsp loader){B}|\((?:test kit|test program|test cartridge|program)\)"
    ))
});
// A cart that only hosts other cartridges or does nothing by itself.
static HOST_NAME: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)^(?:super game boy|sufami turbo|bs-x){B}")));

static PLUS_BIOS: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"\+[\t\n\x0c\r ]*(?:[A-Za-z]+[\t\n\x0c\r ]+)?BIOS{B}")));
static UPDATE_TAG: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)[\(\[](?:[^\)\]]*{B})?(?:update|patch)(?:{B}[^\)\]]*)?[\)\]]")));
static DLC_TAG: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"(?i)[\(\[](?:[^\)\]]*{B})?(?:dlc|add-?on)(?:{B}[^\)\]]*)?[\)\]]|{B}data pack{B}|{B}koma data{B}")));
// Tracks of a disc, kept as files of their own: the first has the game's data.
static TRACK_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[\t\n\x0c\r (\[_-]track[\t\n\x0c\r _-]*0*([0-9]+)\)?\]?[\t\n\x0c\r ]*$"));

/// Says what a file's name, without its extension, says it is. Most names say nothing: `Kind::Unknown` means
/// it's left to the bytes. The second value is the reason, in words for a person.
pub fn classify_name(stem: &str) -> (Kind, &'static str) {
    let bare = tag_free_title(stem);
    // "Game + ST BIOS" is a game that comes with what it needs.
    if PLUS_BIOS.is_match(stem) {
        return (Kind::Unknown, "");
    }
    if BIOS_NAME.is_match(stem) {
        (Kind::Bios, "Its name says it's a BIOS.")
    } else if HOST_NAME.is_match(&bare) {
        (Kind::Utility, "It's a cartridge that hosts other games, and has nothing to play by itself.")
    } else if UTILITY_NAME.is_match(stem) {
        (Kind::Utility, "Its name says it's a utility, not a game.")
    } else if DLC_TAG.is_match(stem) {
        (Kind::Dlc, "Its name says it's extra content for a game.")
    } else if UPDATE_TAG.is_match(stem) {
        (Kind::Update, "Its name says it's an update for a game.")
    } else {
        (Kind::Unknown, "")
    }
}

static BRACKET: LazyLock<Regex> = LazyLock::new(|| re(r"[\t\n\x0c\r ]*[\(\[][^\)\]]*[\)\]]"));

fn tag_free_title(s: &str) -> String {
    BRACKET.replace_all(s, "").trim().to_string()
}

/// Says which track of a disc a name is, or 0.
pub fn track_number(stem: &str) -> i32 {
    let Some(m) = TRACK_NAME.captures(stem) else { return 0 };
    match m[1].parse::<i32>() {
        Ok(n) if n <= 99 => n,
        _ => 0,
    }
}

static DISC_WORD: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|[\t\n\x0c\r _\-\(\[])(?:dis[ck]|cd|dvd|gd)[\t\n\x0c\r _\-]*([0-9]{1,2}|one|two|three|four|five|six)(?:[\t\n\x0c\r _\-]*(?:of|/)[\t\n\x0c\r _\-]*([0-9]{1,2}))?(?:[\t\n\x0c\r _\-\)\]]|$)",
    )
});
// A disc's product code, written in any of the ways it gets written.
static SERIAL_IN_NAME: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|[\t\n\x0c\r _\-\(\[])(SL[UEPKA][SMC]|SC[UEPKA][SMC]|SCED|SLED|SLPM|PAPX|PBPX|UL[UEJK][SM]|UC[UEJK][SM]|NP[UEJH][GH])[-_ ]?([0-9]{3})[-_. ]?([0-9]{2})(?:[\t\n\x0c\r _\-\)\]]|$)",
    )
});
// Files named like web addresses keep their region as one lone letter.
static SLUG_REGION: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)-(u|e|j|usa|eur|jpn)(-|$)"));

/// Reads which disc of how many a name says it is, and what's left of the name without that: "Mega Game (Disc 2
/// of 3)" is 2, 3 and "Mega Game". 0 when it doesn't say.
pub fn disc_in(stem: &str) -> (i32, i32, String) {
    let Some(m) = DISC_WORD.captures(stem) else { return (0, 0, stem.to_string()) };
    let word = m[1].to_lowercase();
    let disc = match word.as_str() {
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        w => w.parse().unwrap_or(0),
    };
    if disc <= 0 {
        return (0, 0, stem.to_string());
    }
    let total = m.get(2).and_then(|t| t.as_str().parse().ok()).unwrap_or(0);
    let whole = m.get(0).expect("whole match");
    let rest = format!("{} {}", &stem[..whole.start()], &stem[whole.end()..]).trim().to_string();
    (disc, total, rest)
}

/// Finds a disc's product code in a name, written as databases write it.
pub fn serial_in(name: &str) -> String {
    match SERIAL_IN_NAME.captures(name) {
        Some(m) => format!("{}-{}{}", m[1].to_uppercase(), &m[2], &m[3]),
        None => String::new(),
    }
}

/// Says a name was written for a web address, not a person: no spaces, and words joined by dashes.
pub fn is_slug(stem: &str) -> bool {
    !stem.contains([' ', '_']) && stem.matches('-').count() >= 2
}

/// Makes a person's name of a web address's: `final-fantasy-vii-u-scus-94163-` is "final fantasy vii". What's
/// taken off goes in the tags.
pub fn unslug(stem: &str) -> String {
    let mut s = SLUG_REGION.replace_all(stem, "$2").to_string();
    if let Some(m) = SERIAL_IN_NAME.find(&s) {
        s = format!("{}-{}", &s[..m.start()], &s[m.end()..]);
    }
    s.replace('-', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

// A set's entries, sorted by what their names say.
static BAD_DUMP: LazyLock<Regex> = LazyLock::new(|| re(r"\[(?:b|h|o|t|p|f|a)[0-9]*[^\]]*\]"));
static TRANSLATED: LazyLock<Regex> = LazyLock::new(|| re(r"\[[Tt][-+][^\]]*\]"));
static HACK_TAG: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\([^)]*{B}hack{B}[^)]*\)|\(hack\)")));
static PUBLIC_DOMAIN: LazyLock<Regex> = LazyLock::new(|| re(r"\(PD\)"));
static PRERELEASE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\((?:beta|alpha|proto|prototype|demo|sample|pre-?release|preview)[^)]*\)"));

/// How good a copy a set's entry is, from what its name says. From best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Quality {
    /// A plain dump of a released game.
    Clean,
    /// Beta, demo, sample.
    Prerelease,
    /// Someone's translation.
    Translated,
    /// Bad dump, overdump, trainer, fix.
    Altered,
    /// Someone's game built on this one.
    Hack,
    /// Homemade: demos, intros.
    PublicDomain,
}

/// Says what an entry's name says about it.
pub fn quality_of(name: &str) -> Quality {
    if PUBLIC_DOMAIN.is_match(name) {
        Quality::PublicDomain
    } else if HACK_TAG.is_match(name) {
        Quality::Hack
    } else if TRANSLATED.is_match(name) {
        Quality::Translated
    } else if BAD_DUMP.is_match(name) {
        Quality::Altered
    } else if PRERELEASE.is_match(name) {
        Quality::Prerelease
    } else {
        Quality::Clean
    }
}
