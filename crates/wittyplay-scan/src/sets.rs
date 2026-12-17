//! Games made of several files, and games kept more than once. Three things happen here, after
//! each file has been judged by itself:
//!
//! - Copies of one file become one game: checksums settle it, however they're named.
//! - The discs of a game become one game with several discs.
//! - Versions of one game (regions, revisions) become one game with other versions on its page.
//!   See [`link_versions`], which needs the games to have been listed first.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use wittyplay_gameid as gameid;

use crate::detect::{GameVerdict, REVIEW_DUPLICATE};
use crate::gopath;
use crate::index::ArchiveIndex;
use crate::names::{clean_name, game_base_name, name_key, search_title};
use crate::scan::ListedGame;

/// A game a scan found: its file (the first disc's, for a game on several), and its discs when it
/// has more than one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Candidate {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub console: String,
    pub verdict: Option<GameVerdict>,
    pub discs: Vec<GameDisc>,
}

/// One disc of a game.
#[derive(Debug, Clone)]
pub(crate) struct GameDisc {
    pub disc: i32,
    pub path: String,
}

/// A game found by a scan.
pub(crate) struct GameFile {
    pub cand: Candidate,
    pub verdict: GameVerdict,
    /// What its name comes down to.
    pub key: String,
    pub disc: i32,
    pub total: i32,
    pub dir: String,
}

/// A file or archive's name for working out its title: what's inside when its own name is no use.
pub(crate) fn file_base_name(p: &str, v: &GameVerdict) -> String {
    if !v.name.is_empty() {
        return v.name.clone();
    }
    game_base_name(&gopath::file_base(p))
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

/// The size of a file, or 0 if it isn't an ordinary one.
pub(crate) fn size_of(p: &str) -> i64 {
    match std::fs::metadata(p) {
        Ok(m) if m.is_file() => m.len() as i64,
        _ => 0,
    }
}

/// The file holding a game: a sheet's first data track, or the file itself.
pub(crate) fn main_file_of(p: &str) -> String {
    if matches!(gopath::file_ext(p).to_lowercase().as_str(), ".cue" | ".gdi" | ".ccd" | ".toc" | ".m3u")
        && let Ok(s) = gameid::read_sheet(Path::new(p))
        && let Some(d) = s.data
        && !d.as_os_str().is_empty()
    {
        return d.to_string_lossy().into_owned();
    }
    p.to_string()
}

/// The checksum of an ordinary file: a pipe would hold a scan up for good, and a device has no end.
pub(crate) fn crc_of_file(p: &str) -> u32 {
    match std::fs::metadata(p) {
        Ok(m) if m.is_file() => {}
        _ => return 0,
    }
    let Ok(mut f) = std::fs::File::open(p) else { return 0 };
    let mut h = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 256 << 10];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(_) => return 0,
        }
    }
    h.finalize()
}

/// Groups games by console and the size of their main file: only games the same size as another
/// can be the same game.
fn same_size(found: &[GameFile]) -> BTreeMap<String, Vec<usize>> {
    let mut by: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, g) in found.iter().enumerate() {
        if g.verdict.payload > 0 {
            by.entry(format!("{}|{}", g.cand.console, g.verdict.payload)).or_default().push(i);
        }
    }
    by
}

impl ArchiveIndex {
    /// Applies what a scan knows about several files at once. It returns the games to list, each
    /// knowing its discs. `step`, when set, is told about each file whose checksum is wanted
    /// ([`ArchiveIndex::checksums_wanted`] of them).
    pub fn merge_games(&mut self, found: Vec<GameFile>, step: Option<&mut dyn FnMut()>) -> Vec<Candidate> {
        let kept = self.drop_duplicates(found, step);
        self.group_discs(kept)
    }

    /// How many of these games `drop_duplicates` looks at the checksum of.
    pub fn checksums_wanted(&self, found: &[GameFile]) -> usize {
        same_size(found).values().filter(|g| g.len() > 1).map(|g| g.len()).sum()
    }

    /// Finds files with the same contents. Only files the same size as another are ever read for
    /// this, and a checksum an archive already holds costs nothing.
    fn drop_duplicates(&mut self, mut found: Vec<GameFile>, mut step: Option<&mut dyn FnMut()>) -> Vec<GameFile> {
        let groups = same_size(&found);
        let mut dup: HashMap<usize, usize> = HashMap::new();
        for group in groups.values() {
            if group.len() < 2 {
                continue;
            }
            let mut by_crc: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
            for &i in group {
                let crc = self.payload_crc(&mut found[i]);
                if let Some(s) = step.as_mut() {
                    s();
                }
                if crc != 0 {
                    by_crc.entry(crc).or_default().push(i);
                }
            }
            for mut same in by_crc.into_values() {
                if same.len() < 2 {
                    continue;
                }
                // The one that needs no unpacking stays, then the one named more plainly.
                same.sort_by_key(|&i| (wittyplay_archive::is_archive(&found[i].cand.path), gopath::file_base(&found[i].cand.path).len()));
                let keep = same[0];
                for &g in &same[1..] {
                    dup.insert(g, keep);
                }
            }
        }
        if dup.is_empty() {
            return found;
        }
        let mut out = Vec::new();
        let mut notes: Vec<(String, i64, String, String)> = Vec::new();
        for (i, g) in found.iter().enumerate() {
            if let Some(k) = dup.get(&i) {
                notes.push((g.cand.path.clone(), g.cand.size, g.cand.console.clone(), gopath::file_base(&found[*k].cand.path)));
            }
        }
        for (p, size, console, keep) in notes {
            self.note_file(&p, size, REVIEW_DUPLICATE, &format!("This is the same game as {keep}: their checksums match."), &console, &[]);
        }
        for (i, g) in found.into_iter().enumerate() {
            if !dup.contains_key(&i) {
                out.push(g);
            }
        }
        out
    }

    /// The checksum of a game's main file. It's kept in its verdict, and a loose file is only read
    /// once.
    fn payload_crc(&mut self, g: &mut GameFile) -> u32 {
        if g.verdict.crc != 0 {
            return g.verdict.crc;
        }
        if wittyplay_archive::is_archive(&g.cand.path) {
            return 0;
        }
        let p = main_file_of(&g.cand.path);
        let crc = crc_of_file(&p);
        if crc == 0 {
            return 0;
        }
        g.verdict.crc = crc;
        let key = format!("{}|{}", self.last_library, g.cand.path);
        if let Some(c) = self.seen_verdicts.get_mut(&key) {
            c.v.crc = crc;
            self.fresh_verdicts.insert(key);
        }
        crc
    }

    /// Turns the discs of one game into one game. What it takes is a name that says which disc it
    /// is, in one folder, for one console. A disc that's missing is fine: its place stays empty,
    /// and the game still has the discs that are there.
    fn group_discs(&mut self, found: Vec<GameFile>) -> Vec<Candidate> {
        let mut sets: HashMap<(String, String, String), Vec<GameFile>> = HashMap::new();
        let mut order: Vec<(String, String, String)> = Vec::new();
        let mut out = Vec::new();
        for g in found {
            if g.disc == 0 {
                out.push(g.cand);
                continue;
            }
            let k = (g.cand.console.clone(), g.dir.clone(), g.key.clone());
            if !sets.contains_key(&k) {
                order.push(k.clone());
            }
            sets.entry(k).or_default().push(g);
        }
        for k in order {
            let mut discs = sets.remove(&k).unwrap_or_default();
            // The same disc twice, and they aren't the same file: the unpacked one first.
            discs.sort_by_key(|g| (g.disc, wittyplay_archive::is_archive(&g.cand.path)));
            let first_path = discs[0].cand.path.clone();
            let mut c = discs[0].cand.clone();
            let mut prev: Option<i32> = None;
            for d in &discs {
                if prev == Some(d.disc) {
                    self.note_file(
                        &d.cand.path,
                        d.cand.size,
                        REVIEW_DUPLICATE,
                        &format!("This is another copy of disc {} of {}.", d.disc, gopath::file_base(&first_path)),
                        &d.cand.console,
                        &[],
                    );
                    continue;
                }
                prev = Some(d.disc);
                c.discs.push(GameDisc { disc: d.disc, path: d.cand.path.clone() });
            }
            out.push(c);
        }
        out
    }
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
    for (i, g) in games.iter().enumerate() {
        let stem = game_base_name(&gopath::file_base(&g.c.path));
        let (key, _, _) = game_key(&stem);
        if key.is_empty() || g.c.console.is_empty() {
            continue;
        }
        let (_, tags) = clean_name(&stem);
        let k = format!("{}|{}", g.c.console, key);
        if !groups.contains_key(&k) {
            order.push(k.clone());
        }
        groups.entry(k).or_default().push(Row { g: i, tags });
    }
    for k in order {
        let mut members: Vec<Row> =
            groups.remove(&k).unwrap_or_default().into_iter().filter(|r| !own.contains(&games[r.g].c.path)).collect();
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
            if heads.contains(&games[r.g].c.path) {
                head = r.g;
                break;
            }
        }
        let head_path = games[head].c.path.clone();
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
