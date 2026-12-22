//! Putting what several sources said into one answer. Sources are in the owner's order and the
//! first with a value wins, except for scores, age ratings and pictures, where there's room for
//! everyone.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::ages::strictest;
use crate::types::{AgeRating, ArtRef, Info, METHOD_MANUAL, Score};

/// One source's answer, with what the server needs to know about the source.
#[derive(Debug, Clone)]
pub struct Answer {
    /// The source's id.
    pub source: String,
    /// What it said.
    pub info: Option<Info>,
}

/// Is shown wherever a source's data is, as its terms ask.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Credit {
    /// The source's id.
    pub source: String,
    /// Its name.
    pub name: String,
    /// Its site.
    pub site: String,
    /// The attribution text.
    pub text: String,
    /// The licence of its data.
    pub license: String,
    /// This game's page there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}

/// The result of merging.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Merged {
    /// The game's name.
    pub title: String,
    /// Regions and revisions.
    pub tags: String,
    /// A description.
    pub description: String,
    /// A release date.
    pub released: String,
    /// Who made it.
    pub developer: String,
    /// Who published it.
    pub publisher: String,
    /// Its series.
    pub franchise: String,
    /// The game's name in its own script, from sources sure enough to name it.
    pub native: String,
    /// The English release's name, from sources sure enough to name it.
    pub english: String,
    /// Its genres.
    pub genres: Vec<String>,
    /// The most who can play at once.
    pub players: i32,
    /// Every rating.
    pub scores: Vec<Score>,
    /// Every board's rating.
    pub ages: Vec<AgeRating>,
    /// Every cover candidate, best first: if one can't be fetched the next is tried.
    pub posters: Vec<String>,
    /// Every backdrop candidate, best first.
    pub backdrops: Vec<String>,
    /// Other pictures.
    pub art: Vec<ArtRef>,
    /// The source of the surest match.
    pub match_source: String,
    /// Its id for the game.
    pub match_id: String,
    /// How it matched.
    pub match_method: String,
    /// How sure it is.
    pub confidence: i32,
    /// The sources whose data ended up in this.
    pub used: Vec<String>,
}

/// How many extra pictures a game keeps track of. They're only fetched when someone looks.
pub const MAX_ART: usize = 12;

/// The least sureness for a source's answer to be used at all.
pub const ACCEPT_CONFIDENCE: i32 = 76;

/// The least sureness for a source's name to replace the file's own. A close match may be a hack
/// or a variant of the game it's close to, which still gets its details, but is called what its
/// file calls it.
pub const RENAME_CONFIDENCE: i32 = 90;

impl Merged {
    /// What to sort by, out of 10: critics if any, otherwise users.
    pub fn rating(&self) -> Option<f64> {
        for kind in ["critic", "user"] {
            let mut sum = 0.0;
            let mut n = 0;
            for s in &self.scores {
                if s.kind == kind {
                    sum += s.value;
                    n += 1;
                }
            }
            if n > 0 {
                return Some(((sum / n as f64 + 0.5) as i64) as f64 / 10.0);
            }
        }
        None
    }

    /// The rating kept for parental controls, as "ESRB T".
    pub fn content_rating(&self) -> String {
        match strictest(&self.ages) {
            Some(a) => format!("{} {}", a.system, a.value),
            None => String::new(),
        }
    }

    /// The youngest age it is for, by the strictest board: what the server holds a person's age limit to.
    pub fn youngest(&self) -> Option<i32> {
        strictest(&self.ages).and_then(|a| a.age)
    }

    /// Says whether anything worth asking another source for is still missing.
    pub fn gaps(&self) -> bool {
        self.description.is_empty()
            || self.posters.is_empty()
            || self.backdrops.is_empty()
            || self.ages.is_empty()
            || self.scores.is_empty()
            || self.genres.is_empty()
            || self.developer.is_empty()
    }
}

/// Puts answers together. A manual choice comes first whatever the order is.
pub fn merge(answers: &[Answer]) -> Merged {
    let mut m = Merged::default();
    let mut used: HashSet<String> = HashSet::new();
    let mut ordered: Vec<&Answer> = Vec::with_capacity(answers.len());
    for a in answers {
        if a.info.as_ref().is_some_and(|i| i.method == METHOD_MANUAL) {
            ordered.push(a);
        }
    }
    for a in answers {
        if a.info.as_ref().is_some_and(|i| i.method != METHOD_MANUAL && i.confidence >= ACCEPT_CONFIDENCE) {
            ordered.push(a);
        }
    }
    fn take(dst: &mut String, v: &str, source: &str, used: &mut HashSet<String>) {
        if dst.is_empty() && !v.is_empty() {
            *dst = v.to_string();
            used.insert(source.to_string());
        }
    }
    let mut seen_score: HashMap<String, bool> = HashMap::new();
    let mut seen_age: HashSet<String> = HashSet::new();
    let mut seen_art: HashSet<String> = HashSet::new();
    for a in ordered {
        let (Some(inf), src) = (&a.info, a.source.as_str()) else { continue };
        if inf.confidence > m.confidence {
            m.match_source = src.to_string();
            m.match_id = inf.id.clone();
            m.match_method = inf.method.clone();
            m.confidence = inf.confidence;
        }
        if inf.confidence >= RENAME_CONFIDENCE {
            take(&mut m.title, &inf.title, src, &mut used);
            take(&mut m.tags, &inf.tags, src, &mut used);
            take(&mut m.native, &inf.native, src, &mut used);
            take(&mut m.english, &inf.english, src, &mut used);
        }
        take(&mut m.description, &inf.description, src, &mut used);
        take(&mut m.released, &inf.released, src, &mut used);
        take(&mut m.developer, &inf.developer, src, &mut used);
        take(&mut m.publisher, &inf.publisher, src, &mut used);
        take(&mut m.franchise, &inf.franchise, src, &mut used);
        if m.genres.is_empty() && !inf.genres.is_empty() {
            m.genres = inf.genres.clone();
            used.insert(src.to_string());
        }
        if m.players == 0 && inf.players > 0 {
            m.players = inf.players;
            used.insert(src.to_string());
        }
        for s in &inf.scores {
            let k = format!("{}|{}", s.source, s.kind).to_lowercase();
            if seen_score.insert(k, true).is_none() {
                m.scores.push(s.clone());
                used.insert(src.to_string());
            }
        }
        for x in &inf.ages {
            if seen_age.insert(x.system.clone()) {
                m.ages.push(x.clone());
                used.insert(src.to_string());
            }
        }
        if !inf.poster.is_empty() {
            m.posters.push(inf.poster.clone());
            m.posters.extend(inf.more_posters.iter().cloned());
            used.insert(src.to_string());
        }
        if !inf.backdrop.is_empty() {
            m.backdrops.push(inf.backdrop.clone());
            m.backdrops.extend(inf.more_backdrops.iter().cloned());
            used.insert(src.to_string());
        }
        for x in &inf.art {
            if m.art.len() < MAX_ART && seen_art.insert(x.ref_.clone()) {
                m.art.push(x.clone());
                used.insert(src.to_string());
            }
        }
    }
    for a in answers {
        if used.contains(&a.source) {
            m.used.push(a.source.clone());
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ages::new_age;

    #[test]
    fn the_strictest_board_says_how_old_one_must_be() {
        let of = |ages: &[(&str, &str)]| {
            Merged { ages: ages.iter().filter_map(|(board, value)| new_age(board, value)).collect(), ..Default::default() }.youngest()
        };
        assert_eq!(of(&[("ESRB", "T"), ("PEGI", "16"), ("USK", "12")]), Some(16));
        assert_eq!(of(&[("ESRB", "M"), ("PEGI", "12")]), Some(17));
        assert_eq!(of(&[("ESRB", "E")]), Some(0));
        assert_eq!(of(&[("ESRB", "RP")]), None, "not decided yet is no rating");
        assert_eq!(of(&[]), None);
    }
}
