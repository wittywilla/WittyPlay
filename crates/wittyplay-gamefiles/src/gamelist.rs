//! gamelist.xml: one file per folder of games, with a <game> entry per game keyed by its <path>
//! (relative to the folder, usually "./Game.sfc"). Pictures are paths relative to the folder too.

use crate::xml::{self, RawNode, Res};
use crate::{MAX_GAMELIST, Names, beside_name, clean_str as clean};
use crate::{details, game_title, players, release_date, replace_if, set_if, split_list};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::BTreeMap;
use wittyplay_file::{Details, Doc, Identity};

/// One <game> entry. Elements this package doesn't know are kept as they are.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct GlGame {
    pub attrs: Vec<(String, String)>,
    pub path: String,
    pub name: String,
    pub sort_name: String,
    pub desc: String,
    pub image: String,
    pub thumbnail: String,
    pub marquee: String,
    pub fanart: String,
    pub rating: String,
    pub release_date: String,
    pub developer: String,
    pub publisher: String,
    pub genre: String,
    pub players: String,
    pub region: String,
    pub lang: String,
    pub md5: String,
    pub crc32: String,
    pub other: Vec<RawNode>,
}

impl GlGame {
    fn set(&mut self, name: &str, v: String) -> Option<String> {
        match name {
            "path" => self.path = v,
            "name" => self.name = v,
            "sortname" => self.sort_name = v,
            "desc" => self.desc = v,
            "image" => self.image = v,
            "thumbnail" => self.thumbnail = v,
            "marquee" => self.marquee = v,
            "fanart" => self.fanart = v,
            "rating" => self.rating = v,
            "releasedate" => self.release_date = v,
            "developer" => self.developer = v,
            "publisher" => self.publisher = v,
            "genre" => self.genre = v,
            "players" => self.players = v,
            "region" => self.region = v,
            "lang" => self.lang = v,
            "md5" => self.md5 = v,
            "crc32" => self.crc32 = v,
            _ => return Some(v),
        }
        None
    }

    fn is_known(name: &str) -> bool {
        matches!(
            name,
            "path"
                | "name"
                | "sortname"
                | "desc"
                | "image"
                | "thumbnail"
                | "marquee"
                | "fanart"
                | "rating"
                | "releasedate"
                | "developer"
                | "publisher"
                | "genre"
                | "players"
                | "region"
                | "lang"
                | "md5"
                | "crc32"
        )
    }

    fn write(&self, out: &mut String) {
        out.push_str(&format!("\t{}", xml::start_tag("game", &self.attrs)));
        let mut put = |name: &str, v: &str, always: bool| {
            if always || !v.is_empty() {
                out.push_str(&format!("\n\t\t<{name}>{}</{name}>", xml::escape(v)));
            }
        };
        put("path", &self.path, true);
        put("name", &self.name, false);
        put("sortname", &self.sort_name, false);
        put("desc", &self.desc, false);
        put("image", &self.image, false);
        put("thumbnail", &self.thumbnail, false);
        put("marquee", &self.marquee, false);
        put("fanart", &self.fanart, false);
        put("rating", &self.rating, false);
        put("releasedate", &self.release_date, false);
        put("developer", &self.developer, false);
        put("publisher", &self.publisher, false);
        put("genre", &self.genre, false);
        put("players", &self.players, false);
        put("region", &self.region, false);
        put("lang", &self.lang, false);
        put("md5", &self.md5, false);
        put("crc32", &self.crc32, false);
        for n in &self.other {
            out.push('\n');
            n.write(out, "\t\t");
        }
        out.push_str("\n\t</game>");
    }
}

fn parse(src: &str) -> Res<(Vec<GlGame>, Vec<RawNode>)> {
    let mut r = Reader::from_str(src);
    let (mut games, mut other) = (Vec::new(), Vec::new());
    let (mut depth, mut root) = (0usize, false);
    loop {
        match r.read_event().map_err(|_| ())? {
            Event::Decl(d) => {
                if let Some(Ok(enc)) = d.encoding()
                    && !xml::utf8_decl_ok(&enc)
                {
                    return Err(());
                }
            }
            ev @ (Event::Start(_) | Event::Empty(_)) => {
                let empty = matches!(ev, Event::Empty(_));
                let (Event::Start(e) | Event::Empty(e)) = ev else { unreachable!() };
                let name = xml::local(&e);
                if depth == 0 {
                    if name != "gameList" {
                        return Err(());
                    }
                    root = true;
                    if !empty {
                        depth += 1;
                    }
                    continue;
                }
                if name == "game" {
                    let mut g = GlGame { attrs: xml::attrs_of(&e)?, ..GlGame::default() };
                    if !empty {
                        loop {
                            match r.read_event().map_err(|_| ())? {
                                ev @ (Event::Start(_) | Event::Empty(_)) => {
                                    let empty = matches!(ev, Event::Empty(_));
                                    let (Event::Start(c) | Event::Empty(c)) = ev else { unreachable!() };
                                    let cname = xml::local(&c);
                                    if GlGame::is_known(&cname) {
                                        let text = if empty { String::new() } else { xml::element_text(&mut r)? };
                                        g.set(&cname, text);
                                    } else {
                                        g.other.push(xml::raw_node(&mut r, src, &c, empty)?);
                                    }
                                }
                                Event::End(_) => break,
                                Event::Eof => return Err(()),
                                _ => {}
                            }
                        }
                    }
                    if games.len() < 100_000 {
                        games.push(g);
                    }
                } else {
                    other.push(xml::raw_node(&mut r, src, &e, empty)?);
                }
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 || !root {
        return Err(());
    }
    Ok((games, other))
}

/// The entries of a folder's gamelist.xml, each with the name of the game file it's about, for a
/// caller to keep: one file is shared by a whole folder of games. `None`: it can't be read.
pub fn split_gamelist(b: &[u8]) -> Option<Vec<(String, String)>> {
    let (games, _) = parse(text_of(b)?).ok()?;
    let one = |g: GlGame| {
        let name = beside_name(&g.path)?;
        let mut out = String::new();
        g.write(&mut out);
        Some((name, out.trim().to_string()))
    };
    Some(games.into_iter().filter_map(one).collect())
}

fn text_of(b: &[u8]) -> Option<&str> {
    if b.len() > MAX_GAMELIST {
        return None;
    }
    std::str::from_utf8(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b)).ok()
}

/// One entry, as [`split_gamelist`] gave it.
pub(crate) fn entry(xml: &str) -> Option<GlGame> {
    parse(&format!("<gameList>{xml}</gameList>")).ok()?.0.into_iter().next()
}

/// The pictures an entry names, by role, of those in the folder.
pub(crate) fn pictures_of(xml: &str, folder: &Names) -> Vec<(String, String)> {
    let Some(g) = entry(xml) else { return Vec::new() };
    let mut out: Vec<(String, String)> = Vec::new();
    for (role, rel) in [("boxfront", &g.thumbnail), ("screenshot", &g.image), ("logo", &g.marquee), ("fanart", &g.fanart)] {
        if let Some(name) = beside_name(rel).and_then(|n| folder.get(&n).map(str::to_string))
            && !out.iter().any(|(_, n)| *n == name)
        {
            out.push((role.into(), name));
        }
    }
    out
}

pub(crate) fn same_path(entry: &str, file: &str) -> bool {
    let p = entry.trim().replace('\\', "/");
    let p = p.strip_prefix("./").unwrap_or(&p);
    p.to_lowercase() == file.to_lowercase()
}

impl GlGame {
    pub fn fill_doc(&self, d: &mut Doc) {
        let m = details(d);
        set_if(&mut m.title, &self.name);
        set_if(&mut m.sort_title, &self.sort_name);
        set_if(&mut m.overview, &clean(&self.desc));
        set_if(&mut m.developer, &self.developer);
        set_if(&mut m.publisher, &self.publisher);
        let gs = split_list(&self.genre);
        if !gs.is_empty() && m.genres.is_empty() {
            m.genres = gs;
        }
        if let Ok(r) = self.rating.trim().parse::<f64>()
            && (0.0..=1.0).contains(&r)
            && m.rating.is_none()
        {
            m.rating = Some(((r * 100.0 + 0.5) as i64) as f64 / 10.0);
        }
        let (y, date) = release_date(&self.release_date);
        if y != 0 && m.year.is_none() {
            m.year = Some(y);
            m.release_date = date;
        }
        if m.players.is_none()
            && let Some(p) = players(&self.players)
        {
            m.players = Some(p);
        }
        let r = split_list(&self.region);
        if !r.is_empty() && m.regions.is_empty() {
            m.regions = r;
        }
        let l = split_list(&self.lang);
        if !l.is_empty() && m.languages.is_empty() {
            m.languages = l;
        }
        if !self.md5.is_empty() || !self.crc32.is_empty() {
            let id = d.game.as_mut().expect("details ensured the game").identity.get_or_insert_with(Identity::default);
            set_if(&mut id.md5, &self.md5.trim().to_lowercase());
            set_if(&mut id.crc32, &self.crc32.trim().to_lowercase());
        }
    }
}

/// Adds or updates the game's entry in its folder's gamelist.xml, of which `old` is what's there:
/// fields the document gives replace the entry's, the rest of the entry and the file are kept.
/// `pictures` are the names its pictures were written under, by role.
pub fn update_gamelist(old: Option<&[u8]>, file: &str, d: &Doc, pictures: &BTreeMap<String, String>) -> Result<Vec<u8>, String> {
    let (mut games, other) = match old {
        Some(b) => text_of(b).and_then(|t| parse(t).ok()).ok_or("gamelist.xml is there but can't be read: left alone")?,
        None => Default::default(),
    };
    let idx = match games.iter().position(|g| same_path(&g.path, file)) {
        Some(i) => i,
        None => {
            games.push(GlGame { path: format!("./{file}"), ..GlGame::default() });
            games.len() - 1
        }
    };
    let g = &mut games[idx];
    let game = d.game.as_ref().ok_or("nothing to write")?;
    if let Some(m) = &game.details {
        replace_if(&mut g.name, &m.title);
        replace_if(&mut g.sort_name, &m.sort_title);
        replace_if(&mut g.desc, &m.overview);
        replace_if(&mut g.developer, &m.developer);
        replace_if(&mut g.publisher, &m.publisher);
        replace_if(&mut g.genre, &m.genres.join(", "));
        replace_if(&mut g.region, &m.regions.join(",").to_lowercase());
        replace_if(&mut g.lang, &m.languages.join(","));
        if let Some(r) = m.rating {
            g.rating = (r / 10.0).to_string();
        }
        if !m.release_date.is_empty() || m.year.is_some() {
            g.release_date = to_gamelist_date(m);
        }
        if let Some(p) = &m.players
            && p.max > 0
        {
            g.players = p.max.to_string();
            if p.min > 0 && p.min < p.max {
                g.players = format!("{}-{}", p.min, p.max);
            }
        }
    }
    if let Some(id) = &game.identity {
        replace_if(&mut g.md5, &id.md5);
        replace_if(&mut g.crc32, &id.crc32);
    }
    for (role, field) in [("boxfront", &mut g.thumbnail), ("screenshot", &mut g.image), ("logo", &mut g.marquee), ("fanart", &mut g.fanart)]
    {
        if let Some(name) = pictures.get(role) {
            *field = format!("./{name}");
        }
    }
    if g.name.is_empty() {
        g.name = game_title(file.rsplit_once('.').map_or(file, |(stem, _)| stem));
    }
    let mut out = String::from(xml::HEADER);
    out.push_str("<gameList>\n");
    let mut first = true;
    for n in &other {
        if !first {
            out.push('\n');
        }
        first = false;
        n.write(&mut out, "\t");
    }
    for g in &games {
        if !first {
            out.push('\n');
        }
        first = false;
        g.write(&mut out);
    }
    out.push_str("\n</gameList>\n");
    Ok(out.into_bytes())
}

fn to_gamelist_date(m: &Details) -> String {
    let d = m.release_date.replace('-', "");
    match d.len() {
        8 => return format!("{d}T000000"),
        6 => return format!("{d}01T000000"),
        4 => return format!("{d}0101T000000"),
        _ => {}
    }
    m.year.map(|y| format!("{y:04}0101T000000")).unwrap_or_default()
}
