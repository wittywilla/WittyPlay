// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The owner's order of regions: which version of a game to prefer when there's more than one. USA
//! first isn't right for everyone. (Moved with this package from the server's game region.)

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::RwLock;

/// The regions someone can put in order.
pub const USA: &str = "usa";
/// Europe.
pub const EUROPE: &str = "europe";
/// Australia.
pub const AUSTRALIA: &str = "australia";
/// Japan.
pub const JAPAN: &str = "japan";
/// Asia.
pub const ASIA: &str = "asia";
/// Brazil.
pub const BRAZIL: &str = "brazil";

/// The order with nothing chosen: what's most useful to an English speaker. Anything else comes
/// after them all.
const DEFAULT_REGIONS: [&str; 6] = [USA, EUROPE, AUSTRALIA, JAPAN, ASIA, BRAZIL];

/// What a region is called in file names, and in the tags made from them.
fn region_word(w: &str) -> Option<&'static str> {
    Some(match w {
        "usa" | "us" | "america" | "canada" => USA,
        "europe" | "eur" | "uk" | "germany" | "france" | "spain" | "italy" | "netherlands" | "holland" | "sweden" | "denmark"
        | "norway" | "finland" | "portugal" | "greece" | "poland" => EUROPE,
        "australia" => AUSTRALIA,
        "japan" | "jpn" => JAPAN,
        "asia" | "korea" | "kor" | "china" | "taiwan" | "hong" => ASIA,
        "brazil" => BRAZIL,
        _ => return None,
    })
}

/// The short forms older sets use, in brackets: (U), (JU). Other short words in brackets are
/// usually languages, so only these count, and only in a file's name.
fn region_codes(w: &str) -> Option<&'static [&'static str]> {
    Some(match w {
        "u" => &[USA],
        "ue" => &[USA, EUROPE],
        "ju" => &[JAPAN, USA],
        "jue" => &[JAPAN, USA, EUROPE],
        "e" | "g" | "f" | "s" | "i" | "h" => &[EUROPE],
        "a" => &[AUSTRALIA],
        "j" => &[JAPAN],
        "k" | "c" => &[ASIA],
        "b" => &[BRAZIL],
        _ => return None,
    })
}

/// A version for every region is as good as the first of them.
const WORLD_REGION: &str = "world";

/// The orders in use: the server's, and those of the libraries that have one of their own.
struct Orders {
    server: Option<Vec<String>>,
    libraries: BTreeMap<i64, Vec<String>>,
}

static CURRENT: RwLock<Orders> = RwLock::new(Orders { server: None, libraries: BTreeMap::new() });

thread_local! {
    /// The library whose games are being chosen among on this thread; 0 for none.
    static LIBRARY: Cell<i64> = const { Cell::new(0) };
}

/// Does something with the games of one library, whose own order of regions then counts wherever versions are chosen
/// among. A library without one goes by the server's.
pub fn in_library<T>(library: i64, f: impl FnOnce() -> T) -> T {
    struct Back(i64);
    impl Drop for Back {
        fn drop(&mut self) {
            LIBRARY.set(self.0);
        }
    }
    let _back = Back(LIBRARY.replace(library));
    f()
}

/// Reads a setting: known regions, in order. Any left out go after those, in the usual order, so a
/// saved order still works when a region is added.
pub(crate) fn parse_regions(setting: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(DEFAULT_REGIONS.len());
    for p in setting.split(',') {
        let p = p.trim().to_lowercase();
        if DEFAULT_REGIONS.contains(&p.as_str()) && !out.contains(&p) {
            out.push(p);
        }
    }
    for r in DEFAULT_REGIONS {
        if !out.iter().any(|x| x == r) {
            out.push(r.to_string());
        }
    }
    out
}

/// Says a setting names only known regions, each once.
pub fn valid_region_order(setting: &str) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    for p in setting.split(',') {
        let p = p.trim();
        if !DEFAULT_REGIONS.contains(&p) || seen.contains(&p) {
            return false;
        }
        seen.push(p);
    }
    true
}

/// Makes this the server's order.
pub fn set_region_order(setting: &str) {
    CURRENT.write().unwrap_or_else(|e| e.into_inner()).server = Some(parse_regions(setting));
}

/// Makes these the orders of the libraries that have one of their own, by the library's id.
pub fn set_library_orders(orders: impl IntoIterator<Item = (i64, String)>) {
    let libraries = orders.into_iter().map(|(id, o)| (id, parse_regions(&o))).collect();
    CURRENT.write().unwrap_or_else(|e| e.into_inner()).libraries = libraries;
}

/// The order in use here: that of the library [`in_library`] names, or the server's.
pub(crate) fn region_order() -> Vec<String> {
    let now = CURRENT.read().unwrap_or_else(|e| e.into_inner());
    match now.libraries.get(&LIBRARY.get()).or(now.server.as_ref()) {
        Some(o) => o.clone(),
        None => DEFAULT_REGIONS.iter().map(|s| s.to_string()).collect(),
    }
}

/// The rank of something from no region in the order.
pub(crate) fn unknown_region() -> usize {
    DEFAULT_REGIONS.len()
}

fn index_of(order: &[String], r: &str) -> usize {
    order.iter().position(|x| x == r).unwrap_or(usize::MAX)
}

/// Says how wanted these tags are, lowest best: the best of the regions they name. A tag has to be
/// a whole word: "Thousand" says nothing about the USA.
pub(crate) fn rank_region_in(tags: &str, order: &[String]) -> usize {
    let mut best = unknown_region();
    each_region_word(&tags.to_lowercase(), |w| {
        if w == WORLD_REGION {
            best = 0;
            return;
        }
        if let Some(r) = region_word(w) {
            best = best.min(index_of(order, r));
        }
    });
    best
}

/// [`rank_region`] for whoever else orders versions of a game by region: which of a game's files
/// leads it in a games library (the scan crate).
pub fn rank_region(tags: &str) -> usize {
    rank_region_in(tags, &region_order())
}

/// Is [`rank_region`] for a file's name, where only what's in brackets says anything: a game can
/// be called America. It reads the short forms older sets use, too.
pub(crate) fn rank_region_file(name: &str) -> usize {
    let mut best = unknown_region();
    let order = region_order();
    let lower = name.to_lowercase();
    let mut n = lower.as_str();
    loop {
        let Some(start) = n.find('(') else { return best };
        n = &n[start + 1..];
        let Some(end) = n.find(')') else { return best };
        let group = &n[..end];
        n = &n[end + 1..];
        if let Some(rs) = region_codes(group) {
            for r in rs {
                best = best.min(index_of(&order, r));
            }
            continue;
        }
        if group == "w" {
            best = 0;
            continue;
        }
        best = best.min(rank_region_in(group, &order));
    }
}

/// Calls `do_` with each run of ASCII lower-case letters.
fn each_region_word(s: &str, mut do_: impl FnMut(&str)) {
    let b = s.as_bytes();
    let mut start: Option<usize> = None;
    for i in 0..=b.len() {
        if i < b.len() && b[i].is_ascii_lowercase() {
            start.get_or_insert(i);
            continue;
        }
        if let Some(st) = start.take() {
            do_(&s[st..i]);
        }
    }
}

#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn region_rank_follows_the_order() {
        let _g = guard();
        set_region_order("");
        assert!(rank_region("USA") < rank_region("Europe") && rank_region("Europe") < rank_region("Japan"));
        set_region_order("japan,europe");
        assert_eq!(region_order(), vec![JAPAN, EUROPE, USA, AUSTRALIA, ASIA, BRAZIL]);
        assert_eq!((rank_region("Japan"), rank_region("Europe"), rank_region("USA")), (0, 1, 2));
        assert_eq!(rank_region("USA, Japan"), 0, "a version for two regions counts for the better one");
        assert_eq!(rank_region("World"), 0, "a version for everywhere is as good as the first choice");
        set_region_order("");
    }

    /// A library with an order of its own goes by it, on the thread that says it is at work on that library and only
    /// while it is, and every other library goes by the server's.
    #[test]
    fn a_librarys_own_order_counts_for_its_games_alone() {
        let _g = guard();
        set_region_order("europe");
        set_library_orders([(4, "japan".to_string())]);
        let first = |library| in_library(library, || region_order()[0].clone());
        assert_eq!((first(4).as_str(), first(5).as_str(), region_order()[0].as_str()), (JAPAN, EUROPE, EUROPE));
        in_library(4, || {
            assert_eq!(std::thread::spawn(|| region_order()[0].clone()).join().unwrap(), EUROPE, "another thread's work");
            assert_eq!(first(5), EUROPE);
            assert_eq!(rank_region("Japan"), 0, "the library is still the one it was");
        });
        set_library_orders([]);
        assert_eq!(first(4), EUROPE);
        set_region_order("");
    }

    #[test]
    fn region_rank_only_reads_whole_words() {
        let _g = guard();
        set_region_order("");
        for s in ["", "Thousand", "Rev 1", "Busan", "Japanese"] {
            assert_eq!(rank_region(s), unknown_region(), "{s:?}");
        }
        assert_eq!(rank_region("Germany"), rank_region("Europe"));
        assert_eq!(rank_region("Canada"), rank_region("USA"));
        assert_eq!(rank_region("Korea"), rank_region("Asia"));
    }

    #[test]
    fn region_rank_file() {
        let _g = guard();
        set_region_order("japan,usa");
        for (name, want) in [
            ("Game (Japan).sfc", 0),
            ("Game (J).sfc", 0),
            ("Game (JU) [!].sfc", 0),
            ("Game (USA).sfc", 1),
            ("Game (U) [!].sfc", 1),
            ("Game (USA, Europe) (Rev 1).z", 1),
            ("Game (W).sfc", 0),
            ("Game (World).sfc", 0),
            ("America (Beta).sfc", unknown_region()),
            ("Japan.sfc", unknown_region()),
            ("Game (En,Ja).sfc", unknown_region()),
            ("Game (unfinished", unknown_region()),
        ] {
            assert_eq!(rank_region_file(name), want, "{name:?}");
        }
        set_region_order("");
    }

    #[test]
    fn region_setting_is_checked() {
        for (v, want) in [
            ("japan,usa", true),
            ("usa", true),
            ("japan, usa", true),
            ("japan,japan", false),
            ("mars", false),
            ("usa,../../etc", false),
            ("usa,europe,australia,asia", true),
        ] {
            assert_eq!(valid_region_order(v), want, "{v:?}");
        }
        assert_eq!(parse_regions("mars,japan,japan"), vec![JAPAN, USA, EUROPE, AUSTRALIA, ASIA, BRAZIL]);
    }
}
