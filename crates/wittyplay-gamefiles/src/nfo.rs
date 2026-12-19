//! A game's .nfo: an XML document named after the game, with a <game> root (a <movie> root, as
//! some programs write for anything, is read too).

use crate::xml::{self, Res};
use crate::{clean_str as clean, details, players, release_date, set_if, split_list};
use quick_xml::Reader;
use quick_xml::events::Event;
use wittyplay_file::{Doc, MAX_LIST_ITEMS};

#[derive(Debug, Default, Clone)]
pub(crate) struct NfoGame {
    pub root: String,
    pub title: String,
    pub original_title: String,
    pub sort_title: String,
    pub plot: String,
    pub outline: String,
    pub year: String,
    pub release_date: String,
    pub premiered: String,
    pub genres: Vec<String>,
    pub developer: String,
    pub publisher: String,
    pub studio: String,
    pub players: String,
    pub rating: String,
    pub region: String,
    pub platform: String,
    pub series: String,
}

fn parse(b: &str) -> Res<NfoGame> {
    let mut r = Reader::from_str(b);
    let mut n = NfoGame::default();
    loop {
        match r.read_event().map_err(|_| ())? {
            Event::Decl(d) => {
                if let Some(Ok(enc)) = d.encoding()
                    && !xml::utf8_decl_ok(&enc)
                {
                    return Err(());
                }
            }
            Event::Start(e) => {
                n.root = xml::local(&e);
                break;
            }
            Event::Empty(e) => {
                n.root = xml::local(&e);
                return Ok(n);
            }
            Event::Eof => return Err(()),
            _ => {}
        }
    }
    loop {
        match r.read_event().map_err(|_| ())? {
            Event::Start(e) => {
                let name = xml::local(&e);
                let text = xml::element_text(&mut r)?;
                n.set(&name, text);
            }
            Event::Empty(e) => n.set(&xml::local(&e), String::new()),
            Event::End(_) => return Ok(n),
            Event::Eof => return Err(()),
            _ => {}
        }
    }
}

impl NfoGame {
    fn set(&mut self, name: &str, v: String) {
        match name {
            "title" => self.title = v,
            "originaltitle" => self.original_title = v,
            "sorttitle" => self.sort_title = v,
            "plot" => self.plot = v,
            "outline" => self.outline = v,
            "year" => self.year = v,
            "releasedate" => self.release_date = v,
            "premiered" => self.premiered = v,
            "genre" => self.genres.push(v),
            "developer" => self.developer = v,
            "publisher" => self.publisher = v,
            "studio" => self.studio = v,
            "players" => self.players = v,
            "rating" => self.rating = v,
            "region" => self.region = v,
            "platform" => self.platform = v,
            "series" => self.series = v,
            _ => {}
        }
    }

    pub fn fill_doc(&self, d: &mut Doc) {
        let m = details(d);
        set_if(&mut m.title, &self.title);
        set_if(&mut m.original_title, &self.original_title);
        set_if(&mut m.sort_title, &self.sort_title);
        set_if(&mut m.overview, &clean(&self.plot));
        set_if(&mut m.overview, &clean(&self.outline));
        set_if(&mut m.developer, &self.developer);
        set_if(&mut m.publisher, &self.publisher);
        set_if(&mut m.publisher, &self.studio);
        set_if(&mut m.series, &self.series);
        if m.genres.is_empty() {
            for g in &self.genres {
                m.genres.extend(split_list(g));
            }
            m.genres.truncate(MAX_LIST_ITEMS);
        }
        if m.year.is_none() {
            for s in [&self.release_date, &self.premiered, &self.year] {
                let (y, date) = release_date(s);
                if y != 0 {
                    m.year = Some(y);
                    m.release_date = date;
                    break;
                }
            }
        }
        if let Ok(r) = self.rating.trim().parse::<f64>()
            && (0.0..=10.0).contains(&r)
            && m.rating.is_none()
        {
            m.rating = Some(r);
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
    }
}

pub(crate) fn read_nfo(p: &std::path::Path) -> Option<NfoGame> {
    let b = crate::read_small(p, crate::MAX_NFO)?;
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b);
    let s = std::str::from_utf8(b).ok()?;
    let n = parse(s).ok()?;
    (n.root == "game" || n.root == "movie").then_some(n)
}

/// The .nfo for a document's details.
pub(crate) fn nfo_of(d: &Doc) -> Option<Vec<u8>> {
    let m = d.game.as_ref()?.details.as_ref()?;
    let mut players_s = String::new();
    if let Some(p) = &m.players
        && p.max > 0
    {
        players_s = p.max.to_string();
        if p.min > 0 && p.min < p.max {
            players_s = format!("{}-{}", p.min, p.max);
        }
    }
    let mut out = String::from(xml::HEADER);
    out.push_str("<game>");
    let mut put = |name: &str, v: &str| {
        if !v.is_empty() {
            out.push_str(&format!("\n  <{name}>{}</{name}>", xml::escape(v)));
        }
    };
    put("title", &m.title);
    put("originaltitle", &m.original_title);
    put("sorttitle", &m.sort_title);
    put("plot", &m.overview);
    put("year", &m.year.map(|y| y.to_string()).unwrap_or_default());
    put("releasedate", &m.release_date);
    for g in &m.genres {
        put("genre", g);
    }
    put("developer", &m.developer);
    put("publisher", &m.publisher);
    put("players", &players_s);
    put("rating", &m.rating.map(|r| r.to_string()).unwrap_or_default());
    put("region", &m.regions.join(", "));
    put("platform", &m.console);
    put("series", &m.series);
    out.push_str("\n</game>\n");
    Some(out.into_bytes())
}
