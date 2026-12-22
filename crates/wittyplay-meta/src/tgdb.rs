//! TheGamesDB, with a key from its site. It counts requests by month and says how many are left in
//! every answer, so this listens rather than guessing. It knows ROM checksums, but mostly it's here
//! for box art.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::client::{Client, clean_date, encode_query, line, lines, null_default as nd, query_escape, text, web_address};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::http::Http;
use crate::names::{best, first_year, name_confidence, name_score, native_name};
use crate::platforms::{join_ints, platform};
use crate::types::*;

type NameMap = Option<HashMap<String, String>>;

/// TheGamesDB.
pub struct Tgdb {
    key: String,
    base: String,
    c: Client,
    // Names for the ids games come with; they rarely change, so they're fetched once.
    names: Mutex<[NameMap; 3]>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TgdbBase {
    #[serde(deserialize_with = "nd")]
    original: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TgdbImage {
    #[serde(rename = "type", deserialize_with = "nd")]
    type_: String,
    #[serde(deserialize_with = "nd")]
    side: String,
    #[serde(deserialize_with = "nd")]
    filename: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TgdbBoxart {
    #[serde(deserialize_with = "nd")]
    base_url: TgdbBase,
    #[serde(deserialize_with = "nd")]
    data: HashMap<String, Vec<TgdbImage>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TgdbIncl {
    #[serde(deserialize_with = "nd")]
    boxart: TgdbBoxart,
}

/// The wrapper round every answer.
#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct TgdbAnswer {
    #[serde(deserialize_with = "nd")]
    data: Value,
    #[serde(rename = "include", deserialize_with = "nd")]
    incl: TgdbIncl,
    #[serde(rename = "remaining_monthly_allowance")]
    remaining: Option<i64>,
    #[serde(rename = "extra_allowance")]
    extra: Option<i64>,
    #[serde(rename = "allowance_refresh_timer")]
    refresh: Option<i64>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub(crate) struct TgdbGame {
    #[serde(deserialize_with = "nd")]
    id: i64,
    #[serde(rename = "game_title", deserialize_with = "nd")]
    title: String,
    #[serde(rename = "release_date", deserialize_with = "nd")]
    released: String,
    #[serde(deserialize_with = "nd")]
    overview: String,
    #[serde(deserialize_with = "nd")]
    players: i32,
    #[serde(deserialize_with = "nd")]
    rating: String,
    #[serde(deserialize_with = "nd")]
    developers: Vec<i64>,
    #[serde(deserialize_with = "nd")]
    publishers: Vec<i64>,
    #[serde(deserialize_with = "nd")]
    genres: Vec<i64>,
    #[serde(deserialize_with = "nd")]
    alternates: Vec<String>,
}

/// How much of the month's allowance is left alone.
pub(crate) const TGDB_FLOOR: i64 = 50;
const TGDB_GAME_FIELDS: &str = "players,publishers,genres,overview,rating,platform,alternates";

fn games_of(a: &TgdbAnswer) -> Vec<TgdbGame> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct D {
        #[serde(deserialize_with = "nd")]
        games: Vec<TgdbGame>,
    }
    serde_json::from_value::<D>(a.data.clone()).map(|d| d.games).unwrap_or_default()
}

fn tgdb_age(rating: &str) -> Option<AgeRating> {
    // Ratings look like "E - Everyone" or "T - Teen".
    let first = rating.trim().split(' ').next().unwrap_or("");
    crate::ages::new_age("ESRB", first)
}

fn pictures(inf: &mut Info, a: &TgdbAnswer, id: i64) {
    let base = web_address(&a.incl.boxart.base_url.original);
    if base.is_empty() {
        return;
    }
    let Some(list) = a.incl.boxart.data.get(&id.to_string()) else { return };
    for img in list {
        let u = web_address(&format!("{base}{}", img.filename));
        if u.is_empty() {
            continue;
        }
        let t = img.type_.as_str();
        if t == "boxart" && img.side == "front" && inf.poster.is_empty() {
            inf.poster = u;
        } else if t == "fanart" && inf.backdrop.is_empty() {
            inf.backdrop = u;
        } else if t == "fanart" && inf.art.len() < 8 {
            inf.art.push(ArtRef { ref_: u, kind: "artwork".into() });
        } else if t == "screenshot" && inf.art.len() < 8 {
            inf.art.push(ArtRef { ref_: u, kind: "screenshot".into() });
        } else if t == "titlescreen" && inf.art.len() < 8 {
            inf.art.push(ArtRef { ref_: u, kind: "title".into() });
        } else if t == "clearlogo" && !has_art(&inf.art, "logo") {
            inf.art.push(ArtRef { ref_: u, kind: "logo".into() });
        }
    }
}

impl Tgdb {
    /// A source with the owner's key (possibly empty).
    pub fn new(http: Arc<dyn Http>, key: &str) -> Tgdb {
        let c = Client::new("TheGamesDB", http, Duration::from_secs(1));
        c.set_secrets(vec![key.to_string()]);
        Tgdb { key: key.to_string(), base: "https://api.thegamesdb.net".into(), c, names: Mutex::new([None, None, None]) }
    }

    /// Changes the least time between requests. Only tests do.
    #[cfg(test)]
    pub(crate) fn c_gap(&self, gap: Duration) {
        self.c.gate().set_gap(gap);
    }

    /// Changes where the API is. Only tests do.
    pub fn with_base(mut self, base: &str) -> Tgdb {
        self.base = base.to_string();
        self
    }

    fn get(&self, ctx: &Ctx, path: &str, q: &[(&str, &str)]) -> Result<TgdbAnswer> {
        if self.key.is_empty() {
            return Err(Error::NotSet);
        }
        let mut pairs = q.to_vec();
        pairs.push(("apikey", &self.key));
        let out: TgdbAnswer = self.c.get(ctx, &format!("{}{}?{}", self.base, path, encode_query(&pairs)))?;
        if let Some(r) = out.remaining
            && r + out.extra.unwrap_or(0) < TGDB_FLOOR
        {
            let mut wait = Duration::from_secs(7 * 24 * 3600);
            if let Some(t) = out.refresh
                && t > 0
            {
                wait = Duration::from_secs(t as u64);
            }
            self.c.gate().pause(wait, "the monthly allowance is nearly used");
        }
        Ok(out)
    }

    /// Resolves a list of ids against one of TheGamesDB's lookup lists. Failing is fine: an id isn't
    /// worth showing, so the field just stays empty.
    fn names(&self, ctx: &Ctx, which: &str, slot: usize, ids: &[i64]) -> Vec<String> {
        if ids.is_empty() {
            return Vec::new();
        }
        let mut have = self.names.lock().unwrap_or_else(|e| e.into_inner());
        if have[slot].is_none() {
            let title = format!("{}{}", which[..1].to_uppercase(), &which[1..]);
            let Ok(a) = self.get(ctx, &format!("/v1/{title}"), &[]) else { return Vec::new() };
            // The list comes beside other things, such as a count, so only it is read.
            let Some(list) = a.data.get(which) else { return Vec::new() };
            let Some(obj) = list.as_object() else { return Vec::new() };
            let mut m = HashMap::new();
            for (id, x) in obj {
                m.insert(id.clone(), x.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string());
            }
            have[slot] = Some(m);
        }
        let m = have[slot].as_ref().unwrap();
        ids.iter().filter_map(|id| m.get(&id.to_string()).filter(|n| !n.is_empty()).cloned()).collect()
    }

    pub(crate) fn info(&self, ctx: &Ctx, g: &TgdbGame, a: &TgdbAnswer) -> Info {
        let mut inf = Info {
            id: g.id.to_string(),
            title: line(&g.title),
            released: clean_date(&g.released),
            description: text(&g.overview),
            url: format!("https://thegamesdb.net/game.php?id={}", g.id),
            ..Default::default()
        };
        if g.players > 0 && g.players <= 64 {
            inf.players = g.players;
        }
        // Its other names say nothing of what each is: one in a script of its own is the game's own.
        for alt in &g.alternates {
            let n = native_name(alt);
            if !n.is_empty() {
                inf.native = n;
                break;
            }
        }
        if let Some(d) = lines(&self.names(ctx, "developers", 0, &g.developers), 1).into_iter().next() {
            inf.developer = d;
        }
        if let Some(d) = lines(&self.names(ctx, "publishers", 1, &g.publishers), 1).into_iter().next() {
            inf.publisher = d;
        }
        inf.genres = lines(&self.names(ctx, "genres", 2, &g.genres), 8);
        if let Some(r) = tgdb_age(&g.rating) {
            inf.ages.push(r);
        }
        pictures(&mut inf, a, g.id);
        inf
    }

    fn platform_of(console: &str) -> String {
        match platform(console) {
            Some(p) if !p.tgdb.is_empty() => join_ints(p.tgdb, ","),
            _ => String::new(),
        }
    }

    fn search_games(&self, ctx: &Ctx, console: &str, title: &str) -> Result<(TgdbAnswer, Vec<TgdbGame>)> {
        let p = Self::platform_of(console);
        let mut q: Vec<(&str, &str)> = vec![("name", title), ("fields", TGDB_GAME_FIELDS), ("include", "boxart")];
        if !p.is_empty() {
            q.push(("filter[platform]", &p));
        }
        let a = self.get(ctx, "/v1.1/Games/ByGameName", &q)?;
        let g = games_of(&a);
        Ok((a, g))
    }
}

impl Source for Tgdb {
    fn about(&self) -> About {
        About {
            id: "tgdb".into(),
            name: "TheGamesDB".into(),
            site: "https://thegamesdb.net".into(),
            why: "Box art and fan art from a community database, and it can recognise some files by checksum.".into(),
            gives: ["description", "dates", "developer", "publisher", "genres", "players", "cover", "screenshots", "backdrop", "age rating"].map(String::from).to_vec(),
            fields: vec![KeyField { setting: "tgdbKey".into(), label: "API key".into(), hint: String::new() }],
            key_url: "https://api.thegamesdb.net/key.php".into(),
            cost: "Free".into(),
            steps: vec!["Make a free account at forums.thegamesdb.net.".into(), "While signed in, open the API key page.".into(), "Copy the key below.".into()],
            limit: "A monthly allowance (about 3,000 requests). It's only asked about games still missing something, and stops when the allowance runs low.".into(),
            sends: "Game names, console names and file checksums".into(),
            credit: "Data and images from TheGamesDB".into(),
            license: "No written terms. Credit given and images kept on this server".into(),
            ..Default::default()
        }
    }

    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        // A checksum costs one request; so does a name. Files are the better question.
        if !q.crcs.is_empty() {
            let hash = format!("{:08x}", q.crcs[0]);
            let p = Self::platform_of(&q.console);
            let mut cq: Vec<(&str, &str)> =
                vec![("hash", &hash), ("filter[type]", "crc"), ("fields", TGDB_GAME_FIELDS), ("include", "boxart")];
            if !p.is_empty() {
                cq.push(("filter[platform]", &p));
            }
            match self.get(ctx, "/v1/Games/ByGameHash", &cq) {
                Err(e) if !e.is_not_found() => return Err(e),
                Err(_) => {}
                Ok(a) => {
                    let games = games_of(&a);
                    if let Some(g) = games.first() {
                        let mut inf = self.info(ctx, g, &a);
                        inf.method = METHOD_CHECKSUM.into();
                        inf.confidence = 100;
                        return Ok(inf);
                    }
                }
            }
        }
        let (a, games) = self.search_games(ctx, &q.console, &q.title)?;
        let (mut best_i, mut best_score) = (-1i32, 0);
        for (i, g) in games.iter().enumerate() {
            let mut names = vec![g.title.as_str()];
            names.extend(g.alternates.iter().map(|s| s.as_str()));
            let (_, score) = best(&q.title, &names);
            if score > best_score {
                best_i = i as i32;
                best_score = score;
            }
        }
        if best_i < 0 || best_score < ACCEPT_SCORE {
            return Err(Error::NotFound);
        }
        let mut inf = self.info(ctx, &games[best_i as usize], &a);
        inf.method = METHOD_NAME.into();
        inf.confidence = name_confidence(best_score);
        Ok(inf)
    }

    fn search(&self, ctx: &Ctx, console: &str, title: &str) -> Result<Vec<Candidate>> {
        let (a, games) = self.search_games(ctx, console, title)?;
        let mut out = Vec::new();
        for g in &games {
            let mut c = Candidate {
                source: "tgdb".into(),
                id: g.id.to_string(),
                title: line(&g.title),
                year: first_year(&g.released),
                score: name_score(title, &g.title),
                ..Default::default()
            };
            let mut inf = Info::default();
            pictures(&mut inf, &a, g.id);
            c.poster = inf.poster;
            out.push(c);
            if out.len() >= 15 {
                break;
            }
        }
        Ok(out)
    }

    fn fetch(&self, ctx: &Ctx, _console: &str, id: &str) -> Result<Info> {
        let n: i64 = id.parse().map_err(|_| Error::NotFound)?;
        let n = n.to_string();
        let a = self.get(ctx, "/v1/Games/ByGameID", &[("id", &n), ("fields", TGDB_GAME_FIELDS), ("include", "boxart")])?;
        let games = games_of(&a);
        let Some(g) = games.first() else { return Err(Error::NotFound) };
        let mut inf = self.info(ctx, g, &a);
        inf.method = METHOD_MANUAL.into();
        inf.confidence = 100;
        Ok(inf)
    }

    fn test(&self, ctx: &Ctx) -> Result<String> {
        if self.key.is_empty() {
            return Err(Error::NotSet);
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Out {
            remaining_monthly_allowance: Option<i64>,
            extra_allowance: Option<i64>,
        }
        let out: Out = self.c.get(ctx, &format!("{}/v1/API/Limit?apikey={}", self.base, query_escape(&self.key)))?;
        if let Some(r) = out.remaining_monthly_allowance {
            return Ok(format!("TheGamesDB accepted this key. {} requests left this month.", r + out.extra_allowance.unwrap_or(0)));
        }
        Ok("TheGamesDB accepted this key.".into())
    }

    /// Its allowance is smaller than some collections.
    fn gaps_only(&self) -> bool {
        true
    }
}
