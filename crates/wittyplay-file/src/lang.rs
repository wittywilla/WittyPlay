//! Languages, as in a .wittyinfo. A file says which language its own text is in ("language") and
//! can carry the same text in others ("translations"), keyed by language tag: ISO 639-1, 639-2 or
//! 639-3 codes and BCP 47 tags with a script or region are all read, and written in their usual
//! form ("ger" becomes "de", "pt_br" becomes "pt-BR"). A player gets the translation closest to
//! their language: the same tag, else the same language.

use crate::Doc;
use crate::check::{Checker, MAX_LONG_TEXT};
use crate::model::{About, Details, Translation};
use std::collections::{BTreeMap, HashMap, HashSet};
use wittyplay_langtag as langtag;

/// The most languages one file carries.
pub const MAX_TRANSLATIONS: usize = 200;

impl Doc {
    pub(crate) fn check_languages(&self, c: &mut Checker) {
        let tag = |c: &mut Checker, w: &str, v: &str| {
            if !v.is_empty() && !langtag::valid(v) {
                c.bad(w, format!("{v:?} is not a language code (use one such as en, deu, pt-BR or zh-Hant)"));
            }
        };
        tag(c, "language", &self.language);
        if let Some(d) = self.game.as_ref().and_then(|g| g.details.as_ref()) {
            for (i, l) in d.languages.iter().enumerate() {
                tag(c, &format!("game.details.languages[{i}]"), l);
            }
        }
        if self.translations.len() > MAX_TRANSLATIONS {
            c.bad("translations", format!("more than {MAX_TRANSLATIONS} languages"));
        }
        let cheats: HashSet<&str> =
            self.game.iter().flat_map(|g| g.cheats.iter()).filter(|ch| !ch.id.is_empty()).map(|ch| ch.id.as_str()).collect();
        let mut seen: HashMap<String, &str> = HashMap::new();
        for (k, tr) in &self.translations {
            let w = format!("translations.{k}");
            let Some(canon) = langtag::canonical(k) else {
                c.bad(&w, format!("{k:?} is not a language code"));
                continue;
            };
            if let Some(other) = seen.get(&canon) {
                c.bad(&w, format!("the same language as {other}"));
            }
            seen.insert(canon, k);
            let Some(tr) = tr else { continue };
            if let Some(d) = &tr.details {
                c.details(&format!("{w}.details"), d);
            }
            for (id, label) in &tr.cheats {
                if !cheats.contains(id.as_str()) {
                    c.bad(&format!("{w}.cheats.{id}"), "names a cheat that isn't in the file");
                }
                c.text(&format!("{w}.cheats.{id}"), label, 120);
            }
            c.text(&format!("{w}.notes"), &tr.notes, MAX_LONG_TEXT);
            c.text(&format!("{w}.saves"), &tr.saves, MAX_LONG_TEXT);
        }
    }

    /// Writes every tag in its usual form, and merges translations that turn out to be the same
    /// language (the later one's text wins).
    pub(crate) fn tidy_languages(&mut self) {
        let canon = |v: &str| langtag::canonical(v).unwrap_or_else(|| v.to_string());
        self.language = canon(&self.language);
        if let Some(d) = self.game.as_mut().and_then(|g| g.details.as_mut()) {
            for l in &mut d.languages {
                *l = canon(l);
            }
        }
        let mut out: BTreeMap<String, Option<Translation>> = BTreeMap::new();
        for (k, tr) in std::mem::take(&mut self.translations) {
            if let Some(tr) = tr
                && serde_json::to_string(&tr).map(|s| s != "{}").unwrap_or(true)
            {
                out.insert(canon(&k), Some(tr));
            }
        }
        self.translations = out;
    }

    /// The game's text in the language closest to `want` (a tag in any form). The file itself is
    /// not changed.
    pub fn localize(&self, want: &str) -> Option<About> {
        let mut g = self.game.clone()?;
        if want.is_empty() || self.translations.is_empty() {
            return Some(g);
        }
        let mut cands: Vec<String> = self.translations.keys().cloned().collect();
        if !self.language.is_empty() {
            cands.insert(0, self.language.clone()); // its own text wins a tie
        }
        let key = langtag::best(want, &cands);
        let tr = self.translations.get(&key).and_then(|t| t.as_ref());
        let Some(tr) = tr else { return Some(g) };
        if key.is_empty() || key == self.language {
            return Some(g);
        }
        if let Some(m) = &tr.details {
            let x = g.details.get_or_insert_with(Details::default);
            x.title = first(&[&m.title, &x.title]);
            x.sort_title = first(&[&m.sort_title, &x.sort_title]);
            x.overview = first(&[&m.overview, &x.overview]);
            x.series = first(&[&m.series, &x.series]);
            if !m.genres.is_empty() {
                x.genres = m.genres.clone();
            }
            if !m.tags.is_empty() {
                x.tags = m.tags.clone();
            }
        }
        for ch in &mut g.cheats {
            if let Some(l) = tr.cheats.get(&ch.id)
                && !l.is_empty()
            {
                ch.label = l.clone();
            }
        }
        g.notes = first(&[&tr.notes, &g.notes]);
        if let Some(s) = g.saves.as_mut() {
            s.notes = first(&[&tr.saves, &s.notes]);
        }
        Some(g)
    }
}

fn first(v: &[&str]) -> String {
    v.iter().find(|s| !s.is_empty()).map_or(String::new(), |s| s.to_string())
}
