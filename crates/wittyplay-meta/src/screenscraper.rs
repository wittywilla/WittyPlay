//! ScreenScraper. Its API may only go in free software, and it identifies each program with a
//! developer id. That id belongs to whoever builds the program, not to the person running it, so it
//! goes in at build time (see [`built_in_dev`]) and never in the repository. A self-built server has
//! none until its builder asks for one, and then the source says so and steps aside. Fields for the
//! owner's own ScreenScraper account raise how much they may ask.
//!
//! Logins travel in addresses here, so nothing built from them is ever stored, logged or sent to a
//! browser: pictures are kept as `ss:` references and only turned into addresses at the moment the
//! server fetches them.

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::client::{Client, MAX_ANSWER, Meter, clean_date, encode_query, line, lines, null_default as nd, query_escape, text};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::http::{Http, Request};
use crate::names::{best, english_name, first_year, name_confidence, name_score, native_name};
use crate::platforms::platform;
use crate::types::*;

/// The developer id and password a copy of the server was built with, set when building a copy to
/// give out: `WITTYPLAY_SS_DEVID=... WITTYPLAY_SS_DEVPASSWORD=... cargo build`.
pub fn built_in_dev() -> (&'static str, &'static str) {
    (option_env!("WITTYPLAY_SS_DEVID").unwrap_or(""), option_env!("WITTYPLAY_SS_DEVPASSWORD").unwrap_or(""))
}

/// Asks screenscraper.fr.
pub struct ScreenScraper {
    user: String,
    password: String,
    dev_user: String,
    dev_pass: String,
    soft_name: String,
    base: String,
    c: Client,
}

/// What the owner typed for ScreenScraper.
#[derive(Debug, Clone, Default)]
pub struct ScreenScraperConfig {
    /// The owner's own account (raises the limits).
    pub user: String,
    /// Its password.
    pub password: String,
    /// What the owner typed, if they have developer access of their own. Otherwise the ones built
    /// in are used.
    pub dev_user: String,
    /// The developer password.
    pub dev_pass: String,
    /// The program's name, default `WittyPlay`.
    pub soft_name: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct SsText {
    #[serde(deserialize_with = "nd")]
    langue: String,
    #[serde(deserialize_with = "nd")]
    region: String,
    #[serde(deserialize_with = "nd")]
    text: String,
    #[serde(rename = "type", deserialize_with = "nd")]
    type_: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct SsMedia {
    #[serde(rename = "type", deserialize_with = "nd")]
    type_: String,
    #[serde(deserialize_with = "nd")]
    region: String,
    #[serde(deserialize_with = "nd")]
    parent: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct SsGenre {
    #[serde(deserialize_with = "nd")]
    noms: Vec<SsText>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct SsSysteme {
    #[serde(deserialize_with = "nd")]
    id: Value,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub(crate) struct SsGame {
    #[serde(deserialize_with = "nd")]
    id: Value,
    #[serde(deserialize_with = "nd")]
    noms: Vec<SsText>,
    #[serde(deserialize_with = "nd")]
    synopsis: Vec<SsText>,
    #[serde(deserialize_with = "nd")]
    dates: Vec<SsText>,
    #[serde(deserialize_with = "nd")]
    editeur: SsText,
    #[serde(rename = "developpeur", deserialize_with = "nd")]
    developpr: SsText,
    #[serde(deserialize_with = "nd")]
    joueurs: SsText,
    #[serde(deserialize_with = "nd")]
    note: SsText,
    #[serde(rename = "classifications", deserialize_with = "nd")]
    classif: Vec<SsText>,
    #[serde(deserialize_with = "nd")]
    genres: Vec<SsGenre>,
    #[serde(deserialize_with = "nd")]
    systeme: SsSysteme,
    #[serde(deserialize_with = "nd")]
    medias: Vec<SsMedia>,
}

/// A number or a string, as text.
pub(crate) fn raw_id(v: &Value) -> String {
    match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// Chooses one region's or language's text: English or the US if there is one.
fn pick(list: &[SsText]) -> String {
    for want in ["en", "us", "wor", "eu", "ss", "uk"] {
        for t in list {
            if (t.langue == want || t.region == want) && !t.text.is_empty() {
                return t.text.clone();
            }
        }
    }
    list.first().map(|t| t.text.clone()).unwrap_or_default()
}

/// Finds a game's name in its own script and its English release's name, from its names by region.
/// A name in another script counts as the game's own only when the game came out first where that
/// name is used: an American game's Japanese name is a translation. When no dates are known, any
/// such name will do, Japan's first.
fn ss_titles(g: &SsGame) -> (String, String) {
    let mut english = String::new();
    for want in ["us", "uk", "eu", "au", "wor"] {
        for t in &g.noms {
            if t.region == want {
                english = english_name(&t.text);
                if !english.is_empty() {
                    break;
                }
            }
        }
        if !english.is_empty() {
            break;
        }
    }
    let (mut origin, mut first) = (String::new(), String::new());
    for d in &g.dates {
        let c = clean_date(&d.text);
        if !c.is_empty() && (first.is_empty() || c < first) {
            first = c;
            origin = d.region.clone();
        }
    }
    match origin.as_str() {
        "" | "wor" | "ss" => {
            for want in ["jp", "kr", "cn", "tw", "ru", ""] {
                for t in &g.noms {
                    if (want.is_empty() || t.region == want) && !native_name(&t.text).is_empty() {
                        return (native_name(&t.text), english);
                    }
                }
            }
        }
        _ => {
            for t in &g.noms {
                if t.region == origin && !native_name(&t.text).is_empty() {
                    return (native_name(&t.text), english);
                }
            }
        }
    }
    (String::new(), english)
}

/// Makes a reference to one of a game's pictures. It holds no login.
fn ss_picture(system: &str, game: &str, media: &str) -> String {
    format!("ss:{system}:{game}:{media}")
}

/// Finds one kind of media, the first region it's listed under.
fn ss_media_name(g: &SsGame, kind: &str) -> String {
    let mut fallback = String::new();
    for m in &g.medias {
        if m.type_ != kind || (m.parent != "jeu" && !m.parent.is_empty()) {
            continue;
        }
        if m.region.is_empty() {
            return kind.to_string();
        }
        if m.region == "us" || m.region == "wor" {
            return format!("{kind}({})", m.region);
        }
        if fallback.is_empty() {
            fallback = format!("{kind}({})", m.region);
        }
    }
    fallback
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct JeuAnswer {
    #[serde(deserialize_with = "nd")]
    response: JeuResponse,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct JeuResponse {
    jeu: Option<SsGame>,
    #[serde(deserialize_with = "nd")]
    jeux: Vec<SsGame>,
    #[serde(deserialize_with = "nd")]
    ssuser: SsUser,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SsUser {
    #[serde(rename = "maxrequestsperday", deserialize_with = "nd")]
    max_per_day: Value,
}

impl ScreenScraper {
    /// A source with what the owner typed. A copy with no developer id of its own uses the one it
    /// was built with.
    pub fn new(http: Arc<dyn Http>, cfg: ScreenScraperConfig) -> ScreenScraper {
        let (mut du, mut dp) = (cfg.dev_user, cfg.dev_pass);
        if du.is_empty() || dp.is_empty() {
            let (a, b) = built_in_dev();
            du = a.to_string();
            dp = b.to_string();
        }
        let c = Client::new("ScreenScraper", http, Duration::from_millis(1200));
        c.set_secrets(vec![cfg.user.clone(), cfg.password.clone(), du.clone(), dp.clone()]);
        ScreenScraper {
            user: cfg.user,
            password: cfg.password,
            dev_user: du,
            dev_pass: dp,
            soft_name: if cfg.soft_name.is_empty() { "WittyPlay".into() } else { cfg.soft_name },
            base: "https://api.screenscraper.fr/api2".into(),
            c,
        }
    }

    /// Changes where the API is. Only tests do.
    pub fn with_base(mut self, base: &str) -> ScreenScraper {
        self.base = base.to_string();
        self
    }

    fn params(&self) -> Result<Vec<(String, String)>> {
        if self.dev_user.is_empty() || self.dev_pass.is_empty() {
            return Err(Error::NotSet);
        }
        let mut q = vec![
            ("devid".to_string(), self.dev_user.clone()),
            ("devpassword".to_string(), self.dev_pass.clone()),
            ("softname".to_string(), self.soft_name.clone()),
            ("output".to_string(), "json".to_string()),
        ];
        if !self.user.is_empty() {
            q.push(("ssid".into(), self.user.clone()));
            q.push(("sspassword".into(), self.password.clone()));
        }
        Ok(q)
    }

    /// Gets an answer, with ScreenScraper's own meanings for its status codes.
    fn ask<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, page: &str, extra: &[(&str, &str)]) -> Result<T> {
        let mut base = self.params()?;
        for (k, v) in extra {
            base.retain(|(bk, _)| bk != k);
            base.push((k.to_string(), v.to_string()));
        }
        let pairs: Vec<(&str, &str)> = base.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let mut req = Request::get(format!("{}/{}?{}", self.base, page, encode_query(&pairs)));
        let res = self.c.do_request(ctx, &mut req, MAX_ANSWER)?;
        let pause = |d: Duration, why: &str| Error::RateLimited(self.c.gate().pause(d, why));
        match res.status {
            200 => {}
            404 => return Err(Error::NotFound),
            401 => return Err(pause(Duration::from_secs(600), "closed to non-members for now")),
            403 => return Err(Error::Key),
            423 | 426 => return Err(pause(Duration::from_secs(3600), &res.status_line())),
            429 => return Err(pause(Duration::from_secs(60), &res.status_line())),
            430 | 431 => return Err(pause(Duration::from_secs(6 * 3600), "today's allowance is used up")),
            _ => return Err(Error::Other(format!("ScreenScraper answered {}", res.status_line()))),
        }
        serde_json::from_slice(&res.body).map_err(|_| {
            // Not JSON: it answers some failures in plain text with a 200.
            if String::from_utf8_lossy(&res.body).to_lowercase().contains("erreur") {
                Error::NotFound
            } else {
                Error::other("ScreenScraper sent something that isn't JSON")
            }
        })
    }

    pub(crate) fn info(&self, g: &SsGame) -> Info {
        let id = raw_id(&g.id);
        let sys = raw_id(&g.systeme.id);
        let mut inf = Info {
            id: id.clone(),
            title: line(&pick(&g.noms)),
            description: text(&pick(&g.synopsis)),
            released: clean_date(&pick(&g.dates)),
            developer: line(&g.developpr.text),
            publisher: line(&g.editeur.text),
            url: format!("https://www.screenscraper.fr/gameinfos.php?gameid={}", query_escape(&id)),
            ..Default::default()
        };
        (inf.native, inf.english) = ss_titles(g);
        let genres: Vec<String> = g.genres.iter().map(|x| pick(&x.noms)).collect();
        inf.genres = lines(&genres, 8);
        // "1-4" and "2" both turn up.
        let mut p = g.joueurs.text.as_str();
        if !p.is_empty() {
            if let Some(i) = p.rfind(['-', '+']) {
                p = &p[i + 1..];
            }
            if let Ok(n) = p.trim().parse::<i32>()
                && n > 0
                && n <= 64
            {
                inf.players = n;
            }
        }
        if let Ok(n) = g.note.text.trim().parse::<f64>()
            && n > 0.0
            && n <= 20.0
        {
            inf.scores.push(Score {
                source: "ScreenScraper".into(),
                kind: "user".into(),
                value: n * 5.0,
                url: inf.url.clone(),
                ..Default::default()
            });
        }
        for c in &g.classif {
            if let Some(r) = crate::ages::new_age(&c.type_, &c.text) {
                inf.ages.push(r);
            }
        }
        let has_sys = !sys.is_empty();
        let m = ss_media_name(g, "box-2D");
        if !m.is_empty() && has_sys {
            inf.poster = ss_picture(&sys, &id, &m);
        }
        let m = ss_media_name(g, "fanart");
        if !m.is_empty() && has_sys {
            inf.backdrop = ss_picture(&sys, &id, &m);
        }
        let m = ss_media_name(g, "ss");
        if !m.is_empty() && has_sys {
            inf.art.push(ArtRef { ref_: ss_picture(&sys, &id, &m), kind: "screenshot".into() });
            if inf.backdrop.is_empty() {
                inf.backdrop = ss_picture(&sys, &id, &m);
            }
        }
        let m = ss_media_name(g, "sstitle");
        if !m.is_empty() && has_sys {
            inf.art.push(ArtRef { ref_: ss_picture(&sys, &id, &m), kind: "title".into() });
        }
        let m = ss_media_name(g, "wheel-hd");
        if !m.is_empty() && has_sys {
            inf.art.push(ArtRef { ref_: ss_picture(&sys, &id, &m), kind: "logo".into() });
        } else {
            let m = ss_media_name(g, "wheel");
            if !m.is_empty() && has_sys {
                inf.art.push(ArtRef { ref_: ss_picture(&sys, &id, &m), kind: "logo".into() });
            }
        }
        inf
    }

    fn search_games(&self, ctx: &Ctx, console: &str, title: &str) -> Result<Vec<SsGame>> {
        let sys;
        let mut q: Vec<(&str, &str)> = vec![("recherche", title)];
        if let Some(p) = platform(console)
            && let Some(first) = p.ss.first()
        {
            sys = first.to_string();
            q.push(("systemeid", &sys));
        }
        let out: JeuAnswer = self.ask(ctx, "jeuRecherche.php", &q)?;
        Ok(out.response.jeux)
    }
}

impl Source for ScreenScraper {
    fn about(&self) -> About {
        let mut a = About {
            id: "screenscraper".into(),
            name: "ScreenScraper".into(),
            site: "https://www.screenscraper.fr".into(),
            why: "Recognises files by checksum across almost every console, with box art, screenshots and scores.".into(),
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
                "score",
                "age ratings",
            ]
            .map(String::from)
            .to_vec(),
            fields: vec![
                KeyField { setting: "ssUser".into(), label: "ScreenScraper user name".into(), hint: String::new() },
                KeyField { setting: "ssPassword".into(), label: "ScreenScraper password".into(), hint: String::new() },
                KeyField {
                    setting: "ssDevId".into(),
                    label: "Developer id".into(),
                    hint: "Only if your copy of the server has none built in".into(),
                },
                KeyField {
                    setting: "ssDevPassword".into(),
                    label: "Developer password".into(),
                    hint: "Only if your copy of the server has none built in".into(),
                },
            ],
            key_url: "https://www.screenscraper.fr/membreinscription.php".into(),
            cost: "Free. A donation raises the limits".into(),
            steps: vec![
                "Make a free account at screenscraper.fr.".into(),
                "Type its user name and password below. They are kept on this server and sent only to ScreenScraper.".into(),
                "A copy of the server with no developer id built in also needs one: ask on ScreenScraper's forum.".into(),
            ],
            limit:
                "About 20,000 requests a day and 1 at a time on a free account. This server asks every 1.2 seconds and stops when told to."
                    .into(),
            sends: "Game names, console names, file checksums and sizes".into(),
            credit: "Data and images from ScreenScraper".into(),
            license: "CC BY-NC-SA 4.0. For free software only; data is kept on this server".into(),
            ..Default::default()
        };
        if self.dev_user.is_empty() {
            a.unavailable = "This copy of the server has no ScreenScraper developer id, which this source needs. To use your own, ask on ScreenScraper's forum and fill it in below.".into();
        }
        a
    }

    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        let p = platform(&q.console);
        if !q.crcs.is_empty() {
            let crc = format!("{:08X}", q.crcs[0]);
            let size = q.size.to_string();
            let sys = p.and_then(|p| p.ss.first()).map(|n| n.to_string());
            let mut cq: Vec<(&str, &str)> = vec![("crc", &crc), ("romtype", "rom"), ("romnom", &q.title)];
            if q.size > 0 {
                cq.push(("romtaille", &size));
            }
            if let Some(s) = &sys {
                cq.push(("systemeid", s));
            }
            match self.ask::<JeuAnswer>(ctx, "jeuInfos.php", &cq) {
                Err(e) if !e.is_not_found() => return Err(e),
                Err(_) => {}
                Ok(out) => {
                    if let Some(jeu) = &out.response.jeu
                        && !raw_id(&jeu.id).is_empty()
                    {
                        let mut inf = self.info(jeu);
                        inf.method = METHOD_CHECKSUM.into();
                        inf.confidence = 100;
                        return Ok(inf);
                    }
                }
            }
        }
        let list = self.search_games(ctx, &q.console, &q.title)?;
        let (mut best_i, mut best_score) = (-1i32, 0);
        for (i, g) in list.iter().enumerate() {
            let names: Vec<&str> = g.noms.iter().map(|n| n.text.as_str()).collect();
            let (_, score) = best(&q.title, &names);
            if score > best_score {
                best_i = i as i32;
                best_score = score;
            }
        }
        if best_i < 0 || best_score < ACCEPT_SCORE {
            return Err(Error::NotFound);
        }
        let mut inf = self.info(&list[best_i as usize]);
        inf.method = METHOD_NAME.into();
        inf.confidence = name_confidence(best_score);
        Ok(inf)
    }

    fn search(&self, ctx: &Ctx, console: &str, title: &str) -> Result<Vec<Candidate>> {
        let list = self.search_games(ctx, console, title)?;
        let mut out = Vec::new();
        for g in &list {
            let name = pick(&g.noms);
            if raw_id(&g.id).is_empty() || name.is_empty() {
                continue;
            }
            // No picture: its address would hold logins.
            out.push(Candidate {
                source: "screenscraper".into(),
                id: raw_id(&g.id),
                title: line(&name),
                year: first_year(&pick(&g.dates)),
                score: name_score(title, &name),
                ..Default::default()
            });
        }
        Ok(out)
    }

    fn fetch(&self, ctx: &Ctx, _console: &str, id: &str) -> Result<Info> {
        if id.parse::<i64>().is_err() {
            return Err(Error::NotFound);
        }
        let out: JeuAnswer = self.ask(ctx, "jeuInfos.php", &[("gameid", id)])?;
        let Some(jeu) = out.response.jeu else { return Err(Error::NotFound) };
        let mut inf = self.info(&jeu);
        inf.method = METHOD_MANUAL.into();
        inf.confidence = 100;
        Ok(inf)
    }

    fn test(&self, ctx: &Ctx) -> Result<String> {
        let page = if self.user.is_empty() { "ssinfraInfos.php" } else { "ssuserInfos.php" };
        let out: JeuAnswer = self.ask(ctx, page, &[])?;
        let n = raw_id(&out.response.ssuser.max_per_day);
        if !n.is_empty() {
            return Ok(format!("ScreenScraper accepted these details. Your account may make {n} requests a day."));
        }
        Ok("ScreenScraper accepted these details.".into())
    }

    /// The address it makes holds logins: it is only ever used to fetch, on the server.
    fn picture_url(&self, r: &str) -> Option<Result<String>> {
        let rest = r.strip_prefix("ss:").unwrap_or(r);
        let parts: Vec<&str> = rest.splitn(3, ':').collect();
        if parts.len() != 3 {
            return Some(Err(Error::other("not a ScreenScraper picture")));
        }
        let mut q = match self.params() {
            Ok(q) => q,
            Err(e) => return Some(Err(e)),
        };
        q.retain(|(k, _)| k != "output");
        for (k, v) in [("systemeid", parts[0]), ("jeuid", parts[1]), ("media", parts[2]), ("outputformat", "png"), ("maxwidth", "1280")] {
            q.retain(|(bk, _)| bk != k);
            q.push((k.to_string(), v.to_string()));
        }
        let pairs: Vec<(&str, &str)> = q.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        Some(Ok(format!("{}/mediaJeu.php?{}", self.base, encode_query(&pairs))))
    }

    /// Stays under a free account's daily limit.
    fn allowance(&self) -> Option<Allowance> {
        Some(Allowance { n: 18000, period: "day" })
    }

    fn set_meter(&self, spend: Option<Meter>) {
        self.c.set_meter(spend);
    }
}
