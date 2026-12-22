// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which files of an archive to unpack for a console, and which one a core opens.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use wittyplay_core::Console;

use crate::error::Error;
use crate::list::{Entry, Listing};
use crate::names::{base_name, path_ext, slash_base};
use crate::region::rank_region_file;

/// One file to unpack: `name` is its name in the archive, `out` its name in the folder (relative,
/// already checked by the caller).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Want {
    /// The name in the archive.
    #[serde(rename = "n")]
    pub name: String,
    /// The name in the folder.
    #[serde(rename = "o")]
    pub out: String,
}

/// A Plan is which files of an archive to unpack and which one a core opens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// What to unpack and where to.
    pub want: Vec<Want>,
    /// The file the core opens, relative to the game's folder.
    pub entry: String,
    /// When set, the discs of a set with no playlist of its own. The playlist is written to
    /// `entry` once they've arrived.
    pub discs: Vec<String>,
    /// How much unpacking should write, as far as the archive says.
    pub size: i64,
}

/// Says whether these extensions include a game for a console.
pub fn holds_game(exts: &[String], c: &Console) -> bool {
    exts.iter().any(|x| c.accepts(x))
}

/// The name a one-file game is always given. It keeps a game's own files (a core may name its
/// saves after what it opened) from depending on what's in the archive, and matches how .zip
/// games have always been run.
pub(crate) const CARTRIDGE_NAME: &str = "game";

/// Never needed to run a game. Disc games unpack everything else, since what a core wants beside a
/// disc goes beyond what a .cue names (.sbi and .sub files).
fn is_junk(x: &str) -> bool {
    matches!(
        x,
        ".txt"
            | ".nfo"
            | ".diz"
            | ".pdf"
            | ".doc"
            | ".rtf"
            | ".htm"
            | ".html"
            | ".url"
            | ".jpg"
            | ".jpeg"
            | ".png"
            | ".gif"
            | ".bmp"
            | ".webp"
            | ".sfv"
            | ".md5"
            | ".sha1"
            | ".dat"
    )
}

// Disc files in the order a choice is made: what lists the discs, then what lists a disc's tracks,
// then the older kinds of those.
fn is_playlist(x: &str) -> bool {
    x == ".m3u"
}
fn is_descriptor(x: &str) -> bool {
    matches!(x, ".cue" | ".gdi")
}
fn is_older_disc(x: &str) -> bool {
    matches!(x, ".ccd" | ".toc")
}
fn is_image(x: &str) -> bool {
    matches!(x, ".chd" | ".pbp" | ".cdi" | ".iso" | ".cso" | ".img" | ".bin" | ".rvz" | ".gcz")
}

fn lower_ext(name: &str) -> String {
    path_ext(name).to_lowercase()
}

/// [`choose`] when someone has picked which file to play. If it's gone from the archive, the rules
/// choose as usual.
pub fn choose_entry(l: &Listing, c: &Console, archive_name: &str, entry: &str) -> Result<Plan, Error> {
    if !entry.is_empty() {
        for e in &l.entries {
            if e.name == entry && c.accepts(&lower_ext(&e.name)) {
                return Ok(one_plan(e));
            }
        }
    }
    choose(l, c, archive_name)
}

/// Decides what to unpack for a console. `archive_name` is the archive's own file name: a file
/// inside named the same is the likely one.
pub fn choose(l: &Listing, c: &Console, archive_name: &str) -> Result<Plan, Error> {
    let mut cands: Vec<Entry> = Vec::new();
    let mut biggest: i64 = 0;
    for e in &l.entries {
        if c.accepts(&lower_ext(&e.name)) {
            cands.push(e.clone());
            biggest = biggest.max(e.size);
        }
    }
    if cands.is_empty() {
        return Err(Error::NoGame);
    }
    // A small file beside a big one isn't a version of it: a readme.md is no Mega Drive game. A
    // disc's sheets are small, and are what describes it.
    let kept: Vec<Entry> = cands
        .into_iter()
        .filter(|e| {
            let x = lower_ext(&e.name);
            is_playlist(&x) || is_descriptor(&x) || is_older_disc(&x) || e.size < 0 || e.size.saturating_mul(64) >= biggest
        })
        .collect();
    let cands = kept;
    let base = base_name(archive_name).to_lowercase();
    for tier in [is_playlist as fn(&str) -> bool, is_descriptor, is_older_disc] {
        let got = with_exts(&cands, tier);
        if !got.is_empty() {
            return Ok(choose_plan(l, c, got, &base, true));
        }
    }
    let got = with_exts(&cands, is_image);
    if got.len() > 1 && disc_set(&got) {
        return Ok(choose_plan(l, c, got, &base, false));
    }
    Ok(one_plan(best(&cands, &base)))
}

fn with_exts(list: &[Entry], exts: fn(&str) -> bool) -> Vec<Entry> {
    list.iter().filter(|e| exts(&lower_ext(&e.name))).cloned().collect()
}

/// For a disc game. `described`: these files name others, so everything that might be one of those
/// comes too. Discs of one set with no playlist get one, on consoles that can open one.
fn choose_plan(l: &Listing, c: &Console, mut got: Vec<Entry>, base: &str, described: bool) -> Plan {
    let mut p = Plan::default();
    if is_playlist(&lower_ext(&got[0].name)) {
        p.entry = best(&got, base).name.clone();
    } else if got.len() > 1 && disc_set(&got) && c.accepts(".m3u") {
        natural_sort(&mut got);
        p.discs = got.iter().map(|e| e.name.clone()).collect();
        p.entry = format!("{CARTRIDGE_NAME}.m3u");
    } else if got.len() > 1 && disc_set(&got) {
        natural_sort(&mut got);
        p.entry = got[0].name.clone();
    } else {
        p.entry = best(&got, base).name.clone();
    }
    if !described {
        // Bare images name nothing else: take only the discs.
        for e in &got {
            p.want.push(Want { name: e.name.clone(), out: e.name.clone() });
            p.size += e.size.max(0);
        }
        return p;
    }
    for e in &l.entries {
        if !is_junk(&lower_ext(&e.name)) {
            p.want.push(Want { name: e.name.clone(), out: e.name.clone() });
            p.size += e.size.max(0);
        }
    }
    p
}

/// A game in one file.
fn one_plan(e: &Entry) -> Plan {
    let out = format!("{CARTRIDGE_NAME}{}", lower_ext(&e.name));
    Plan { want: vec![Want { name: e.name.clone(), out: out.clone() }], entry: out, discs: Vec::new(), size: e.size.max(0) }
}

static DISC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[\t\n\f\r (\[_-](disc|disk|cd|side)[\t\n\f\r _-]*[0-9a-d]+(?-u:\b)").expect("a fixed pattern"));

/// Names that all say which disc they are, rather than being different versions of one disc.
fn disc_set(list: &[Entry]) -> bool {
    list.iter().all(|e| DISC_RE.is_match(slash_base(&e.name)))
}

static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").expect("a fixed pattern"));

/// Puts Disc 2 before Disc 10.
pub(crate) fn natural_sort(list: &mut [Entry]) {
    let key = |s: &str| -> String {
        NUMBER_RE
            .replace_all(&s.to_lowercase(), |m: &regex::Captures| {
                let t = &m[0];
                match t.parse::<i64>() {
                    Ok(n) if n <= 99_999_999 => (100_000_000 + n).to_string(),
                    _ => t.to_string(),
                }
            })
            .into_owned()
    };
    let mut keyed: Vec<(String, Entry)> = list.iter().map(|e| (key(&e.name), e.clone())).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    for (slot, (_, e)) in list.iter_mut().zip(keyed) {
        *slot = e;
    }
}

/// Picks one of several candidates. Sets that merge many versions of a game into one archive are
/// the usual reason there's a choice at all: the one named after the archive, then a verified dump
/// in the owner's preferred region, and bad dumps and hacks last. A tie goes to the first in the
/// archive, as it always has.
fn best<'a>(list: &'a [Entry], base: &str) -> &'a Entry {
    let mut top = &list[0];
    let mut top_score = score(&top.name, base);
    for e in &list[1..] {
        let s = score(&e.name, base);
        if s > top_score {
            top = e;
            top_score = s;
        }
    }
    top
}

static BAD_DUMP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\[(b|h|o|t|p|f|a)[0-9]*[^\]]*\]|\((beta|proto|prototype|demo|sample|hack|pirate|unl)[^)]*\)|\([^)]*(?-u:\b)hack(?-u:\b)[^)]*\)|\(pd\)")
        .expect("a fixed pattern")
});

/// Whether a file's tags say it isn't the game as it was released: a hack, a bad dump, a prototype.
pub fn altered(name: &str) -> bool {
    BAD_DUMP_RE.is_match(slash_base(name))
}

/// Says how good a choice a file in an archive is, against the archive's own name without its
/// extension, in lower case.
pub fn score(name: &str, base: &str) -> i64 {
    let n = slash_base(name);
    let mut s: i64 = 0;
    let stem = &n[..n.len() - path_ext(n).len()];
    if stem.to_lowercase() == base.to_lowercase() {
        s += 32;
    }
    // Named for the archive but for its tags, as a set's main game is. A Satellaview broadcast in
    // the same set needs a receiver's cartridge to play at all.
    if let Some((title, _)) = n.split_once(" (")
        && title.to_lowercase() == base.trim().to_lowercase()
    {
        s += 16;
    }
    if n.starts_with("BS ") {
        s -= 4;
    }
    if n.contains("[!]") {
        s += 3;
    }
    // A plain dump in a region someone wants beats a verified one they can't read.
    s += (8 - 2 * rank_region_file(n) as i64).max(0);
    if BAD_DUMP_RE.is_match(n) {
        s -= 16;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::region::{TEST_LOCK, set_region_order};
    use wittyplay_core::by_id;

    fn entries(names: &[&str]) -> Listing {
        Listing { entries: names.iter().map(|n| Entry { name: n.to_string(), size: 10, crc: 0 }).collect(), partial: false }
    }

    fn console(id: &str) -> Console {
        by_id(id).unwrap_or_else(|| panic!("no console {id}"))
    }

    #[test]
    fn choose_cases() {
        let (ps1, snes, n64) = (console("ps1"), console("snes"), console("n64"));
        struct C(&'static str, Vec<&'static str>, &'static Console, &'static str, &'static str, usize, usize);
        let ps1: &'static Console = Box::leak(Box::new(ps1));
        let snes: &'static Console = Box::leak(Box::new(snes));
        let n64: &'static Console = Box::leak(Box::new(n64));
        let cases = vec![
            C("one cartridge", vec!["Game.sfc"], snes, "Game.7z", "game.sfc", 1, 0),
            C("cartridge with notes", vec!["readme.txt", "Game.SMC"], snes, "Game.7z", "game.smc", 1, 0),
            C("n64", vec!["Game.z64"], n64, "Game.zip", "game.z64", 1, 0),
            C("cue over bin", vec!["Game.bin", "Game.cue", "readme.txt", "art.jpg"], ps1, "Game.7z", "Game.cue", 2, 0),
            C(
                "tracks and .sbi come too",
                vec!["Game (Track 1).bin", "Game (Track 2).bin", "Game.cue", "Game.sbi"],
                ps1,
                "Game.7z",
                "Game.cue",
                4,
                0,
            ),
            C("nested", vec!["inner/Game.bin", "inner/Game.cue"], ps1, "Game.7z", "inner/Game.cue", 2, 0),
            C(
                "playlist first",
                vec!["Game (Disc 1).cue", "Game (Disc 2).cue", "Game (Disc 1).bin", "Game (Disc 2).bin", "Game.m3u"],
                ps1,
                "Game.7z",
                "Game.m3u",
                5,
                0,
            ),
            C(
                "discs get a playlist",
                vec!["Game (Disc 2).cue", "Game (Disc 1).cue", "Game (Disc 1).bin", "Game (Disc 2).bin"],
                ps1,
                "Game.7z",
                "game.m3u",
                4,
                2,
            ),
            C(
                "versions of one disc don't",
                vec!["Game (USA).cue", "Game (Europe).cue", "Game (USA).bin", "Game (Europe).bin"],
                ps1,
                "Game.7z",
                "Game (USA).cue",
                4,
                0,
            ),
            C(
                "the archive's own name wins",
                vec!["Game (USA).cue", "Game (Europe).cue", "Game (USA).bin", "Game (Europe).bin"],
                ps1,
                "Game (Europe).7z",
                "Game (Europe).cue",
                4,
                0,
            ),
            C("bare discs", vec!["Game (Disc 1).chd", "Game (Disc 2).chd"], ps1, "Game.7z", "game.m3u", 2, 2),
            C("one bare image", vec!["Game.iso", "readme.txt"], ps1, "Game.7z", "game.iso", 1, 0),
            C("a bin with no cue", vec!["Game.bin"], ps1, "Game.7z", "game.bin", 1, 0),
        ];
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_region_order("");
        for c in cases {
            let p = choose(&entries(&c.1), c.2, c.3).unwrap_or_else(|e| panic!("{}: {e}", c.0));
            assert!(
                p.entry == c.4 && p.want.len() == c.5 && p.discs.len() == c.6,
                "{}: entry {:?}, {} files, {} discs: {:?}",
                c.0,
                p.entry,
                p.want.len(),
                p.discs.len(),
                p
            );
        }
        assert_eq!(choose(&entries(&["photo.jpg", "Game.gba"]), snes, "x.7z"), Err(Error::NoGame));
    }

    #[test]
    fn choose_among_merged_versions() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_region_order("");
        let snes = console("snes");
        let p = choose(
            &entries(&["Game (J).sfc", "Game (U) [b1].sfc", "Game (E).sfc", "Game (U) [!].sfc", "Game (U) [h1].sfc"]),
            &snes,
            "Merged.7z",
        )
        .unwrap();
        assert_eq!(p.want[0].name, "Game (U) [!].sfc");
        // All else equal, the first in the archive, as has always been the case for a .zip.
        let p = choose(&entries(&["b.sfc", "a.sfc"]), &snes, "x.zip").unwrap();
        assert_eq!(p.want[0].name, "b.sfc");
    }

    #[test]
    fn the_owners_region_order_chooses_among_versions() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let snes = console("snes");
        let list = entries(&["Game (U) [!].sfc", "Game (E).sfc", "Game (J).sfc", "Game (J) [h1].sfc"]);
        set_region_order("japan,europe");
        assert_eq!(choose(&list, &snes, "Merged.7z").unwrap().want[0].name, "Game (J).sfc");
        set_region_order("europe,japan");
        assert_eq!(choose(&list, &snes, "Merged.7z").unwrap().want[0].name, "Game (E).sfc");
        set_region_order("");
    }

    #[test]
    fn discs_sort_naturally() {
        let mut discs: Vec<Entry> = ["Game (Disc 10).cue", "Game (Disc 2).cue", "Game (Disc 1).cue"]
            .iter()
            .map(|n| Entry { name: n.to_string(), size: 0, crc: 0 })
            .collect();
        natural_sort(&mut discs);
        assert_eq!(discs[0].name, "Game (Disc 1).cue");
        assert_eq!(discs[2].name, "Game (Disc 10).cue");
    }

    #[test]
    fn sets_play_their_main_game() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_region_order("");
        let c = console("snes");
        for (archive, names, want) in [
            ("Mega Quest.7z", vec!["BS Mega Quest Part 1 (J).smc", "Mega Quest (J).smc"], "Mega Quest (J).smc"),
            ("Mega Quest.7z", vec!["Mega Quest Expert (J).smc", "Mega Quest (J).smc"], "Mega Quest (J).smc"),
            ("Mega Quest.7z", vec!["Mega Quest (J) [!].smc", "Mega Quest (U).smc"], "Mega Quest (U).smc"),
            ("Mega Quest.7z", vec!["Mega Quest (U) [b1].smc", "Mega Quest (E).smc"], "Mega Quest (E).smc"),
            ("Mega Quest.7z", vec!["Mega Quest (Fan Remix Hack).smc", "Mega Quest (J).smc"], "Mega Quest (J).smc"),
            ("Mega Quest.7z", vec!["Intro by Someone (PD).smc", "Other Name (J).smc"], "Other Name (J).smc"),
        ] {
            let l =
                Listing { entries: names.iter().map(|n| Entry { name: n.to_string(), size: 1 << 20, crc: 0 }).collect(), partial: false };
            let plan = choose(&l, &c, archive).unwrap();
            assert!(plan.want.len() == 1 && plan.want[0].name == want, "{names:?}: {plan:?}, want {want}");
        }
        // A readme beside a real game is no version of it.
        let md = console("md");
        let l = Listing {
            entries: vec![Entry { name: "readme.md".into(), size: 2000, crc: 0 }, Entry { name: "game.bin".into(), size: 1 << 20, crc: 0 }],
            partial: false,
        };
        assert_eq!(choose(&l, &md, "Mega Quest.zip").unwrap().want[0].name, "game.bin");
    }

    #[test]
    fn choose_entry_takes_the_picked_file() {
        let snes = console("snes");
        let l = entries(&["a.sfc", "b.sfc"]);
        assert_eq!(choose_entry(&l, &snes, "x.zip", "b.sfc").unwrap().want[0].name, "b.sfc");
        assert_eq!(choose_entry(&l, &snes, "x.zip", "gone.sfc").unwrap().want[0].name, "a.sfc");
        assert!(holds_game(&[".sfc".into()], &snes) && !holds_game(&[".txt".into()], &snes));
    }
}
