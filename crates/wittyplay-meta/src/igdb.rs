//! IGDB, through the owner's own Twitch application. Each owner's id has its own allowance of 4
//! requests a second; we use 3. Caching is what its FAQ asks for.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::client::{Client, encode_query, line, lines, null_default as nd, path_escape, text, unix_date, web_address};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::http::{Http, Request};
use crate::names::{best, english_name, first_year, name_confidence, name_score, native_name};
use crate::platforms::{join_ints, platform};
use crate::types::*;

/// IGDB.
pub struct Igdb {
    client_id: String,
    secret: String,
    token_url: String,
    base: String,
    image_base: String,
    c: Client,
    token: Mutex<(String, Option<Instant>)>,
}

pub(crate) const IGDB_FIELDS: &str = "fields id,name,slug,url,summary,storyline,first_release_date,aggregated_rating,aggregated_rating_count,rating,rating_count,cover.image_id,screenshots.image_id,artworks.image_id,genres.name,franchises.name,involved_companies.company.name,involved_companies.developer,involved_companies.publisher,multiplayer_modes.offlinemax,multiplayer_modes.offlinecoopmax,game_modes.slug,age_ratings.organization.name,age_ratings.rating_category.rating,platforms,alternative_names.name,alternative_names.comment;";

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbImage {
    #[serde(deserialize_with = "nd")]
    image_id: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbName {
    #[serde(deserialize_with = "nd")]
    name: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbCompany {
    #[serde(deserialize_with = "nd")]
    company: IgdbName,
    #[serde(deserialize_with = "nd")]
    developer: bool,
    #[serde(deserialize_with = "nd")]
    publisher: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbMulti {
    #[serde(rename = "offlinemax", deserialize_with = "nd")]
    offline_max: i32,
    #[serde(rename = "offlinecoopmax", deserialize_with = "nd")]
    offline_coop_max: i32,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbMode {
    #[serde(deserialize_with = "nd")]
    slug: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbCategory {
    #[serde(deserialize_with = "nd")]
    rating: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbAge {
    #[serde(deserialize_with = "nd")]
    organization: IgdbName,
    #[serde(deserialize_with = "nd")]
    rating_category: IgdbCategory,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct IgdbAlt {
    #[serde(deserialize_with = "nd")]
    name: String,
    #[serde(deserialize_with = "nd")]
    comment: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub(crate) struct IgdbGame {
    #[serde(deserialize_with = "nd")]
    id: i64,
    #[serde(deserialize_with = "nd")]
    name: String,
    #[serde(deserialize_with = "nd")]
    url: String,
    #[serde(deserialize_with = "nd")]
    summary: String,
    #[serde(deserialize_with = "nd")]
    storyline: String,
    #[serde(rename = "first_release_date", deserialize_with = "nd")]
    first_release: i64,
    #[serde(deserialize_with = "nd")]
    aggregated_rating: f64,
    #[serde(rename = "aggregated_rating_count", deserialize_with = "nd")]
    aggregated_count: i32,
    #[serde(deserialize_with = "nd")]
    rating: f64,
    #[serde(deserialize_with = "nd")]
    rating_count: i32,
    cover: Option<IgdbImage>,
    #[serde(deserialize_with = "nd")]
    screenshots: Vec<IgdbImage>,
    #[serde(deserialize_with = "nd")]
    artworks: Vec<IgdbImage>,
    #[serde(deserialize_with = "nd")]
    genres: Vec<IgdbName>,
    #[serde(deserialize_with = "nd")]
    franchises: Vec<IgdbName>,
    #[serde(deserialize_with = "nd")]
    involved_companies: Vec<IgdbCompany>,
    #[serde(deserialize_with = "nd")]
    multiplayer_modes: Vec<IgdbMulti>,
    #[serde(deserialize_with = "nd")]
    game_modes: Vec<IgdbMode>,
    #[serde(deserialize_with = "nd")]
    age_ratings: Vec<IgdbAge>,
    // Alternative names carry a comment saying what each is: "Japanese title - original",
    // "Japanese title - romanization", "Acronym" and so on.
    #[serde(deserialize_with = "nd")]
    alternative_names: Vec<IgdbAlt>,
}

pub(crate) fn round1(v: f64) -> f64 {
    ((v * 10.0 + 0.5) as i64) as f64 / 10.0
}

pub(crate) fn escape_apicalypse(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace(['\n', '\r'], " ")
}

impl Igdb {
    /// A source with the owner's Twitch application's id and secret (possibly empty).
    pub fn new(http: Arc<dyn Http>, client_id: &str, secret: &str) -> Igdb {
        let c = Client::new("IGDB", http, Duration::from_millis(340));
        c.set_secrets(vec![client_id.to_string(), secret.to_string()]);
        Igdb {
            client_id: client_id.to_string(),
            secret: secret.to_string(),
            token_url: "https://id.twitch.tv/oauth2/token".into(),
            base: "https://api.igdb.com/v4".into(),
            image_base: "https://images.igdb.com/igdb/image/upload".into(),
            c,
            token: Mutex::new((String::new(), None)),
        }
    }

    /// Changes where the token, the API and the images are. Only tests do.
    pub fn with_bases(mut self, token_url: &str, base: &str, image_base: &str) -> Igdb {
        self.token_url = token_url.to_string();
        self.base = base.to_string();
        self.image_base = image_base.to_string();
        self
    }

    /// Gets a token, or reuses the one we have. It lasts about two months.
    fn oauth(&self, ctx: &Ctx) -> Result<String> {
        if self.client_id.is_empty() || self.secret.is_empty() {
            return Err(Error::NotSet);
        }
        let mut t = self.token.lock().unwrap_or_else(|e| e.into_inner());
        if !t.0.is_empty() && t.1.is_some_and(|e| Instant::now() < e) {
            return Ok(t.0.clone());
        }
        let form = encode_query(&[("client_id", &self.client_id), ("client_secret", &self.secret), ("grant_type", "client_credentials")]);
        let mut req = Request::post(self.token_url.clone(), form.into_bytes());
        req.set_header("Content-Type", "application/x-www-form-urlencoded");
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Tok {
            #[serde(deserialize_with = "nd")]
            access_token: String,
            #[serde(deserialize_with = "nd")]
            expires_in: i64,
        }
        let out: Tok = match self.c.json(ctx, &mut req) {
            Ok(o) => o,
            Err(Error::NotFound) => return Err(Error::Key),
            Err(e) => return Err(e),
        };
        if out.access_token.is_empty() {
            return Err(Error::Key);
        }
        t.0 = out.access_token.clone();
        t.1 = Some(Instant::now() + Duration::from_secs((out.expires_in - 3600).max(60) as u64));
        Ok(out.access_token)
    }

    /// Asks IGDB something; a token it no longer takes is replaced, once.
    fn post<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, endpoint: &str, body: &str) -> Result<T> {
        let mut attempt = 0;
        loop {
            let tok = self.oauth(ctx)?;
            let mut req = Request::post(format!("{}/{}", self.base, endpoint), body.as_bytes().to_vec());
            req.set_header("Client-ID", &self.client_id);
            req.set_header("Authorization", &format!("Bearer {tok}"));
            req.set_header("Content-Type", "text/plain");
            match self.c.json::<T>(ctx, &mut req) {
                Err(Error::Key) if attempt == 0 => {
                    self.token.lock().unwrap_or_else(|e| e.into_inner()).0.clear();
                    attempt += 1;
                }
                r => return r,
            }
        }
    }

    fn image(&self, id: &str, size: &str) -> String {
        if id.is_empty() {
            return String::new();
        }
        format!("{}/t_{}/{}.jpg", self.image_base, size, path_escape(id))
    }

    pub(crate) fn info(&self, g: &IgdbGame) -> Info {
        let mut inf = Info {
            id: g.id.to_string(),
            title: line(&g.name),
            description: text(&g.summary),
            released: unix_date(g.first_release),
            url: web_address(&g.url),
            ..Default::default()
        };
        if inf.description.is_empty() {
            inf.description = text(&g.storyline);
        }
        // IGDB names a game as it was released in English. Its own name is the alternative name
        // marked as the original, when that is in a script of its own.
        inf.english = english_name(&g.name);
        for a in &g.alternative_names {
            if a.comment.to_lowercase().contains("original") {
                let n = native_name(&a.name);
                if !n.is_empty() {
                    inf.native = n;
                    break;
                }
            }
        }
        for c in &g.involved_companies {
            if c.developer && inf.developer.is_empty() {
                inf.developer = line(&c.company.name);
            }
            if c.publisher && inf.publisher.is_empty() {
                inf.publisher = line(&c.company.name);
            }
        }
        let genres: Vec<&str> = g.genres.iter().map(|x| x.name.as_str()).collect();
        inf.genres = lines(&genres, 8);
        if let Some(f) = g.franchises.first() {
            inf.franchise = line(&f.name);
        }
        for m in &g.multiplayer_modes {
            inf.players = inf.players.max(m.offline_max).max(m.offline_coop_max);
        }
        if inf.players == 0 {
            for m in &g.game_modes {
                if m.slug == "single-player" {
                    inf.players = 1;
                }
            }
        }
        inf.players = inf.players.min(64);
        if let Some(c) = &g.cover {
            inf.poster = self.image(&c.image_id, "cover_big_2x");
        }
        for (i, a) in g.artworks.iter().enumerate() {
            if i == 0 {
                inf.backdrop = self.image(&a.image_id, "1080p");
            }
            if i < 4 {
                inf.art.push(ArtRef { ref_: self.image(&a.image_id, "1080p"), kind: "artwork".into() });
            }
        }
        for (i, a) in g.screenshots.iter().enumerate() {
            if i >= 8 {
                break;
            }
            inf.art.push(ArtRef { ref_: self.image(&a.image_id, "screenshot_huge"), kind: "screenshot".into() });
            if inf.backdrop.is_empty() {
                inf.backdrop = self.image(&a.image_id, "1080p");
            }
        }
        if g.aggregated_rating > 0.0 && g.aggregated_rating <= 100.0 {
            inf.scores.push(Score {
                source: "IGDB critics".into(),
                kind: "critic".into(),
                value: round1(g.aggregated_rating),
                votes: g.aggregated_count,
                url: inf.url.clone(),
            });
        }
        if g.rating > 0.0 && g.rating <= 100.0 {
            inf.scores.push(Score {
                source: "IGDB users".into(),
                kind: "user".into(),
                value: round1(g.rating),
                votes: g.rating_count,
                url: inf.url.clone(),
            });
        }
        for a in &g.age_ratings {
            if let Some(r) = crate::ages::new_age(&a.organization.name, &a.rating_category.rating) {
                inf.ages.push(r);
            }
        }
        inf
    }

    fn search_games(&self, ctx: &Ctx, console: &str, title: &str, limit: usize) -> Result<Vec<IgdbGame>> {
        let mut q = format!("search \"{}\"; {} limit {};", escape_apicalypse(title), IGDB_FIELDS, limit);
        if let Some(p) = platform(console)
            && !p.igdb.is_empty()
        {
            q = format!(
                "search \"{}\"; {} where platforms = ({}); limit {};",
                escape_apicalypse(title),
                IGDB_FIELDS,
                join_ints(p.igdb, ","),
                limit
            );
        }
        self.post(ctx, "games", &q)
    }
}

impl Source for Igdb {
    fn about(&self) -> About {
        About {
            id: "igdb".into(),
            name: "IGDB".into(),
            site: "https://www.igdb.com".into(),
            why: "The fullest source: covers, art, critic and user scores, and age ratings from every major board.".into(),
            gives: [
                "description",
                "dates",
                "developer",
                "publisher",
                "genres",
                "players",
                "cover",
                "screenshots",
                "backdrop",
                "critic score",
                "user score",
                "age ratings",
            ]
            .map(String::from)
            .to_vec(),
            fields: vec![
                KeyField { setting: "igdbClientId".into(), label: "Client ID".into(), hint: String::new() },
                KeyField { setting: "igdbClientSecret".into(), label: "Client secret".into(), hint: String::new() },
            ],
            key_url: "https://dev.twitch.tv/console/apps".into(),
            cost: "Free for non-commercial use".into(),
            steps: vec![
                "Sign in at dev.twitch.tv (a free Twitch account with two-factor sign-in turned on).".into(),
                "Register an application: any name, with http://localhost as the OAuth redirect address, category Application Integration."
                    .into(),
                "Open the application, press New Secret, and copy its Client ID and the secret below.".into(),
            ],
            limit: "4 requests a second, no monthly limit. This server uses 3.".into(),
            sends: "Game names and console names".into(),
            credit: "Game data and images from IGDB".into(),
            license: "IGDB's terms, through Twitch's developer agreement. Free for non-commercial use".into(),
            ..Default::default()
        }
    }

    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        let games = self.search_games(ctx, &q.console, &q.title, 10)?;
        let names: Vec<&str> = games.iter().map(|g| g.name.as_str()).collect();
        let (i, score) = best(&q.title, &names);
        if i < 0 || score < ACCEPT_SCORE {
            return Err(Error::NotFound);
        }
        let mut inf = self.info(&games[i as usize]);
        inf.method = METHOD_NAME.into();
        inf.confidence = name_confidence(score);
        Ok(inf)
    }

    fn search(&self, ctx: &Ctx, console: &str, title: &str) -> Result<Vec<Candidate>> {
        let games = self.search_games(ctx, console, title, 15)?;
        let mut out = Vec::new();
        for g in &games {
            let mut c = Candidate {
                source: "igdb".into(),
                id: g.id.to_string(),
                title: line(&g.name),
                year: first_year(&unix_date(g.first_release)),
                score: name_score(title, &g.name),
                ..Default::default()
            };
            if let Some(cv) = &g.cover {
                c.poster = self.image(&cv.image_id, "cover_small");
            }
            out.push(c);
        }
        Ok(out)
    }

    fn fetch(&self, ctx: &Ctx, _console: &str, id: &str) -> Result<Info> {
        let n: i64 = id.parse().map_err(|_| Error::NotFound)?;
        let games: Vec<IgdbGame> = self.post(ctx, "games", &format!("{IGDB_FIELDS} where id = {n}; limit 1;"))?;
        let Some(g) = games.first() else { return Err(Error::NotFound) };
        let mut inf = self.info(g);
        inf.method = METHOD_MANUAL.into();
        inf.confidence = 100;
        Ok(inf)
    }

    fn test(&self, ctx: &Ctx) -> Result<String> {
        let _: Vec<serde_json::Value> = self.post(ctx, "games", "fields id; limit 1;")?;
        Ok("IGDB accepted these details.".into())
    }
}
