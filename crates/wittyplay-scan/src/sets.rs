//! What names say about which files are one game: the discs of a set, and versions of one game
//! (regions, revisions), which go under one tile.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use wittyplay_gameid as gameid;

use crate::detect::GameVerdict;
use wittyplay_core::paths;
use crate::names::{clean_name, game_base_name, name_key, search_title};

/// A game as `game_items` has it, with which game it's another version of.
#[derive(Debug, Clone, Default)]
pub(crate) struct ListedGame {
    pub path: String,
    pub console: String,
    pub version_of: String,
    pub version_label: String,
}

/// A file or archive's name for working out its title: what's inside when its own name is no use.
pub(crate) fn file_base_name(p: &str, v: &GameVerdict) -> String {
    if !v.name.is_empty() {
        return v.name.clone();
    }
    game_base_name(&paths::file_base(p))
}

/// What's left of a name once everything that isn't its title has gone.
pub(crate) fn game_key(stem: &str) -> (String, i32, i32) {
    let (disc, total, stem) = if gameid::is_slug(stem) {
        let (d, t, rest) = gameid::disc_in(stem);
        (d, t, gameid::unslug(&rest))
    } else {
        gameid::disc_in(stem)
    };
    let (title, _) = clean_name(&stem);
    (name_key(&search_title(&title)), disc, total)
}

// ---------------------------------------------------------------- versions of one game

/// Spots a pre-release, which is never what to show first.
static VERSION_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?-u:\b)(?:beta|alpha|proto|prototype|demo|sample|pre-?release|preview|hack|pirate)(?-u:\b)")
        .unwrap_or_else(|e| panic!("pattern: {e}"))
});

/// Orders versions of a game: a released version in the owner's preferred region first, then the
/// newest revision of it. Lower is better.
fn version_rank(tags: &str) -> usize {
    let mut rank = 100 * wittyplay_archive::rank_region(tags);
    if VERSION_TAG_RE.is_match(&tags.to_lowercase()) {
        rank += 1000;
    }
    rank
}

static REVISION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?-u:\b)(?:rev|v|version)(?-u:\s)*\.?(?-u:\s)*([0-9a-z.]+)").unwrap_or_else(|e| panic!("pattern: {e}"))
});

fn revision_of(tags: &str) -> String {
    REVISION_RE.captures(tags).map(|m| m[1].to_lowercase()).unwrap_or_default()
}

/// Puts versions of one game under one tile: games with the same name, on one console, in one
/// library. Which goes first stays first once chosen (`heads` are the games other versions were
/// under after the last scan), as a person's saves belong to it. Someone who has split a game off
/// (`own`) has the last word. A game's own title is what its file calls it here, not what a source
/// does, so nothing changes when a lookup comes back.
///
/// It sets `version_of` and `version_label` on the games that go under another.
pub(crate) fn link_versions(games: &mut [ListedGame], own: &HashSet<String>, heads: &HashSet<String>) {
    struct Row {
        g: usize,
        tags: String,
    }
    let mut groups: HashMap<String, Vec<Row>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for (i, g) in games.iter_mut().enumerate() {
        g.version_of.clear();
        g.version_label.clear();
        let stem = game_base_name(&paths::file_base(&g.path));
        let (key, _, _) = game_key(&stem);
        if key.is_empty() || g.console.is_empty() {
            continue;
        }
        let (_, tags) = clean_name(&stem);
        let k = format!("{}|{}", g.console, key);
        if !groups.contains_key(&k) {
            order.push(k.clone());
        }
        groups.entry(k).or_default().push(Row { g: i, tags });
    }
    for k in order {
        let mut members: Vec<Row> = groups.remove(&k).unwrap_or_default().into_iter().filter(|r| !own.contains(&games[r.g].path)).collect();
        if members.len() < 2 {
            continue;
        }
        // Only versions that really differ belong together: two files with no region or revision
        // to tell them apart are different games that share a name.
        let labels: HashSet<String> = members.iter().map(|r| r.tags.to_lowercase()).collect();
        if labels.len() < 2 {
            continue;
        }
        members.sort_by(|a, b| {
            let (ra, rb) = (version_rank(&a.tags), version_rank(&b.tags));
            // The newest revision of the same region.
            ra.cmp(&rb).then_with(|| revision_of(&b.tags).cmp(&revision_of(&a.tags)))
        });
        let mut head = members[0].g;
        // One already at the head of these keeps its place.
        for r in &members {
            if heads.contains(&games[r.g].path) {
                head = r.g;
                break;
            }
        }
        let head_path = games[head].path.clone();
        for r in &members {
            if r.g == head {
                continue;
            }
            let mut label = r.tags.clone();
            if label.len() > 80 {
                let mut cut = 80;
                while !label.is_char_boundary(cut) {
                    cut -= 1;
                }
                label.truncate(cut);
            }
            games[r.g].version_of = head_path.clone();
            games[r.g].version_label = label;
        }
    }
}
