//! RAWG, with the owner's own free key. 20,000 requests a month, and its terms ask for a link back
//! on every page showing its data, which the game page gives.

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;

use crate::client::{Client, Meter, clean_date, encode_query, line, lines, null_default as nd, path_escape, text, web_address};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::http::Http;
use crate::igdb::round1;
use crate::names::{best, english_name, first_year, name_confidence, name_score, native_name};
use crate::platforms::{join_ints, platform};
use crate::types::*;

/// RAWG.
pub struct Rawg {
    key: String,
    base: String,
    c: Client,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct RawgName {
    #[serde(deserialize_with = "nd")]
    name: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct RawgShot {
    #[serde(deserialize_with = "nd")]
    image: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub(crate) struct RawgGame {
    #[serde(deserialize_with = "nd")]
    id: i64,
    #[serde(deserialize_with = "nd")]
    slug: String,
    #[serde(deserialize_with = "nd")]
    name: String,
    #[serde(deserialize_with = "nd")]
    released: String,
    #[serde(rename = "background_image", deserialize_with = "nd")]
    background: String,
    #[serde(rename = "background_image_additional", deserialize_with = "nd")]
    additional: String,
    #[serde(deserialize_with = "nd")]
    rating: f64,
    #[serde(deserialize_with = "nd")]
    rating_top: f64,
    #[serde(rename = "ratings_count", deserialize_with = "nd")]
    ratings: i32,
    #[serde(deserialize_with = "nd")]
    metacritic: i32,
    #[serde(rename = "metacritic_url", deserialize_with = "nd")]
    meta_url: String,
    #[serde(deserialize_with = "nd")]
    description: String,
    #[serde(rename = "description_raw", deserialize_with = "nd")]
    raw: String,
    #[serde(deserialize_with = "nd")]
    genres: Vec<RawgName>,
    #[serde(deserialize_with = "nd")]
    developers: Vec<RawgName>,
    #[serde(deserialize_with = "nd")]
    publishers: Vec<RawgName>,
    #[serde(rename = "esrb_rating")]
    esrb: Option<RawgName>,
    #[serde(rename = "short_screenshots", deserialize_with = "nd")]
    shots: Vec<RawgShot>,
    // Alternative names come with a game's own page, not in searches.
    #[serde(deserialize_with = "nd")]
    alternative_names: Vec<String>,
}

/// Turns RAWG's words into the board's own letters.
fn rawg_esrb(name: &str) -> &'static str {
    match name {
        "Everyone" => "E",
        "Everyone 10+" => "E10+",
        "Teen" => "T",
        "Mature" => "M",
        "Adults Only" => "AO",
        _ => "",
    }
}

fn names(l: &[RawgName]) -> Vec<&str> {
    l.iter().map(|x| x.name.as_str()).collect()
}

impl Rawg {
    /// A source with the owner's key (possibly empty).
    pub fn new(http: Arc<dyn Http>, key: &str) -> Rawg {
        let c = Client::new("RAWG", http, Duration::from_millis(500));
        c.set_secrets(vec![key.to_string()]);
        Rawg { key: key.to_string(), base: "https://api.rawg.io/api".into(), c }
    }

    /// Changes where the API is. Only tests do.
    pub fn with_base(mut self, base: &str) -> Rawg {
        self.base = base.to_string();
        self
    }

    fn get<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, path: &str, q: &[(&str, &str)]) -> Result<T> {
        if self.key.is_empty() {
            return Err(Error::NotSet);
        }
        let mut pairs = q.to_vec();
        pairs.push(("key", &self.key));
        self.c.get(ctx, &format!("{}{}?{}", self.base, path, encode_query(&pairs)))
    }

    fn search_games(&self, ctx: &Ctx, console: &str, title: &str, size: usize) -> Result<Vec<RawgGame>> {
        let size = size.to_string();
        let plats;
        let mut q: Vec<(&str, &str)> = vec![("search", title), ("search_precise", "true"), ("page_size", &size)];
        if let Some(p) = platform(console)
            && !p.rawg.is_empty()
        {
            plats = join_ints(p.rawg, ",");
            q.push(("platforms", &plats));
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Out {
            #[serde(deserialize_with = "nd")]
            results: Vec<RawgGame>,
        }
        let o: Out = self.get(ctx, "/games", &q)?;
        Ok(o.results)
    }

    pub(crate) fn info(&self, g: &RawgGame) -> Info {
        let mut inf = Info {
            id: g.id.to_string(),
            title: line(&g.name),
            released: clean_date(&g.released),
            backdrop: web_address(&g.background),
            ..Default::default()
        };
        if !g.slug.is_empty() {
            inf.url = format!("https://rawg.io/games/{}", path_escape(&g.slug));
        }
        inf.description = text(&g.raw);
        if inf.description.is_empty() {
            inf.description = text(&g.description);
        }
        // RAWG names a game in English; one of its other names in a script of its own is the game's own.
        inf.english = english_name(&g.name);
        for a in &g.alternative_names {
            let n = native_name(a);
            if !n.is_empty() {
                inf.native = n;
                break;
            }
        }
        inf.genres = lines(&names(&g.genres), 8);
        if let Some(d) = lines(&names(&g.developers), 1).into_iter().next() {
            inf.developer = d;
        }
        if let Some(p) = lines(&names(&g.publishers), 1).into_iter().next() {
            inf.publisher = p;
        }
        let a = web_address(&g.additional);
        if !a.is_empty() {
            inf.art.push(ArtRef { ref_: a, kind: "artwork".into() });
        }
        for (i, sh) in g.shots.iter().enumerate() {
            // The first of these is the background image again.
            let a = web_address(&sh.image);
            if !a.is_empty() && i > 0 && inf.art.len() < 8 {
                inf.art.push(ArtRef { ref_: a, kind: "screenshot".into() });
            }
        }
        if g.metacritic > 0 && g.metacritic <= 100 {
            inf.scores.push(Score {
                source: "Metacritic".into(),
                kind: "critic".into(),
                value: g.metacritic as f64,
                url: web_address(&g.meta_url),
                ..Default::default()
            });
        }
        if g.rating > 0.0 && g.ratings > 0 {
            let top = if g.rating_top <= 0.0 { 5.0 } else { g.rating_top };
            let v = g.rating / top * 100.0;
            if v <= 100.0 {
                inf.scores.push(Score {
                    source: "RAWG users".into(),
                    kind: "user".into(),
                    value: round1(v),
                    votes: g.ratings,
                    url: inf.url.clone(),
                });
            }
        }
        if let Some(e) = &g.esrb
            && let Some(r) = crate::ages::new_age("ESRB", rawg_esrb(&e.name))
        {
            inf.ages.push(r);
        }
        inf
    }
}

impl Source for Rawg {
    fn about(&self) -> About {
        About {
            id: "rawg".into(),
            name: "RAWG".into(),
            site: "https://rawg.io".into(),
            why: "Metacritic scores, user scores and wide backdrops, for newer and better-known games.".into(),
            gives: [
                "description",
                "dates",
                "developer",
                "publisher",
                "genres",
                "backdrop",
                "screenshots",
                "critic score",
                "user score",
                "ESRB rating",
            ]
            .map(String::from)
            .to_vec(),
            fields: vec![KeyField { setting: "rawgKey".into(), label: "API key".into(), hint: String::new() }],
            key_url: "https://rawg.io/login/?forward=developer".into(),
            cost: "Free".into(),
            steps: vec![
                "Make a free account at rawg.io.".into(),
                "Open the API key page and fill in the short form.".into(),
                "Copy the key below.".into(),
            ],
            limit: "20,000 requests a month. This server stops at 18,000 and carries on the next month.".into(),
            sends: "Game names and console names".into(),
            credit: "Data and images from RAWG".into(),
            license: "RAWG's API terms: free with a link back to RAWG".into(),
            ..Default::default()
        }
    }

    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        let games = self.search_games(ctx, &q.console, &q.title, 8)?;
        let ns: Vec<&str> = games.iter().map(|g| g.name.as_str()).collect();
        let (i, score) = best(&q.title, &ns);
        if i < 0 || score < ACCEPT_SCORE {
            return Err(Error::NotFound);
        }
        // A search leaves out the description and who made it.
        let mut inf = self.fetch(ctx, &q.console, &games[i as usize].id.to_string())?;
        inf.method = METHOD_NAME.into();
        inf.confidence = name_confidence(score);
        if inf.art.is_empty() {
            inf.art = self.info(&games[i as usize]).art;
        }
        Ok(inf)
    }

    fn search(&self, ctx: &Ctx, console: &str, title: &str) -> Result<Vec<Candidate>> {
        let games = self.search_games(ctx, console, title, 15)?;
        Ok(games
            .iter()
            .map(|g| Candidate {
                source: "rawg".into(),
                id: g.id.to_string(),
                title: line(&g.name),
                year: first_year(&g.released),
                poster: web_address(&g.background),
                score: name_score(title, &g.name),
                ..Default::default()
            })
            .collect())
    }

    fn fetch(&self, ctx: &Ctx, _console: &str, id: &str) -> Result<Info> {
        if id.parse::<i64>().is_err() {
            return Err(Error::NotFound);
        }
        let g: RawgGame = self.get(ctx, &format!("/games/{id}"), &[])?;
        if g.id == 0 {
            return Err(Error::NotFound);
        }
        let mut inf = self.info(&g);
        inf.method = METHOD_MANUAL.into();
        inf.confidence = 100;
        Ok(inf)
    }

    fn test(&self, ctx: &Ctx) -> Result<String> {
        let _: serde_json::Value = self.get(ctx, "/platforms", &[("page_size", "1")])?;
        Ok("RAWG accepted this key.".into())
    }

    fn allowance(&self) -> Option<Allowance> {
        Some(Allowance { n: 18000, period: "month" })
    }

    fn set_meter(&self, spend: Option<Meter>) {
        self.c.set_meter(spend);
    }

    /// Two requests a game adds up quickly.
    fn gaps_only(&self) -> bool {
        true
    }
}
