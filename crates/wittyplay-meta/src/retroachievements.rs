//! RetroAchievements lists a game's achievements, through the owner's own Web API key. It isn't
//! asked about games while the library is looked up: it's asked when someone opens a game, and only
//! then (it is a "sidecar", see [`Source::sidecar`]).
//!
//! Nothing about a game file leaves this server. Each console's list of games, with every checksum
//! each is known by, is fetched whole and kept for a week; the file's checksum is looked up in it
//! here. A game's achievements are kept for three days, and their pictures for good, as a picture's
//! name changes when it does.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::client::{Client, encode_query, line, null_default};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::http::{Http, Request};
use crate::lazy::lazy_re;
use crate::types::*;

const RA_LIST_FRESH: i64 = 7 * 24 * 3600;
const RA_GAME_FRESH: i64 = 3 * 24 * 3600;
const RA_BADGE_MAX: usize = 512 << 10;

fn epoch() -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH
}

fn age_secs(t: OffsetDateTime) -> i64 {
    (OffsetDateTime::now_utc() - t).whole_seconds()
}

/// One achievement, as it's shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RaAchievement {
    /// Its id.
    pub id: i32,
    /// Its name.
    pub title: String,
    /// What to do.
    pub description: String,
    /// Its points.
    pub points: i32,
    /// Its picture's name at RetroAchievements.
    pub badge: String,
    /// Where it comes in the game's list.
    pub order: i32,
}

/// One game and its achievements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RaGame {
    /// Its id at RetroAchievements.
    pub id: i32,
    /// Its name.
    pub title: String,
    /// All its achievements' points.
    pub points: i32,
    /// Its achievements.
    #[serde(deserialize_with = "null_default")]
    pub achievements: Vec<RaAchievement>,
    /// When this was fetched.
    #[serde(with = "time::serde::rfc3339")]
    pub fetched: OffsetDateTime,
}

impl Default for RaGame {
    fn default() -> RaGame {
        RaGame { id: 0, title: String::new(), points: 0, achievements: Vec::new(), fetched: epoch() }
    }
}

impl RaGame {
    /// The game's page at RetroAchievements.
    pub fn url(&self) -> String {
        format!("https://retroachievements.org/game/{}", self.id)
    }

    /// Says whether this picture is one of the game's.
    pub fn has_badge(&self, name: &str) -> bool {
        self.achievements.iter().any(|a| a.badge == name)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct RaListGame {
    id: i32,
    title: String,
    points: i32,
    count: i32,
    #[serde(deserialize_with = "null_default")]
    hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct RaList {
    #[serde(with = "time::serde::rfc3339")]
    fetched: OffsetDateTime,
    #[serde(deserialize_with = "null_default")]
    games: Vec<RaListGame>,
    #[serde(skip)]
    by_hash: HashMap<String, usize>,
}

impl Default for RaList {
    fn default() -> RaList {
        RaList { fetched: epoch(), games: Vec::new(), by_hash: HashMap::new() }
    }
}

impl RaList {
    fn index(&mut self) {
        self.by_hash = HashMap::with_capacity(self.games.len() * 2);
        for (i, g) in self.games.iter().enumerate() {
            for h in &g.hashes {
                self.by_hash.insert(h.clone(), i);
            }
        }
    }
}

#[derive(Default)]
struct RaState {
    lists: HashMap<i32, Arc<RaList>>,
    games: HashMap<i32, Arc<RaGame>>,
}

/// The achievements source.
pub struct RetroAchievements {
    key: String,
    http: Arc<dyn Http>,
    dir: PathBuf,
    base: String,
    media_base: String,
    c: Client,
    media: Client,
    state: Mutex<RaState>,
}

lazy_re!(RA_HASH_RE, r"^[0-9a-f]{32}$");
lazy_re!(RA_BADGE_RE, r"^[0-9]{1,10}$");

/// Says whether a name could be one of RetroAchievements' pictures.
pub fn valid_badge(name: &str) -> bool {
    RA_BADGE_RE.is_match(name)
}

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

impl RetroAchievements {
    /// A source with the owner's Web API key (possibly empty), keeping what it learns in `dir`.
    /// No limit is published; one request a second is well within anything reasonable.
    pub fn new(http: Arc<dyn Http>, key: &str, dir: impl Into<PathBuf>) -> RetroAchievements {
        let s = RetroAchievements {
            key: key.to_string(),
            http: http.clone(),
            dir: dir.into(),
            base: "https://retroachievements.org/API".into(),
            media_base: "https://media.retroachievements.org".into(),
            c: Client::new("RetroAchievements", http.clone(), Duration::from_secs(1)),
            media: Client::new("RetroAchievements", http, Duration::from_millis(100)),
            state: Mutex::new(RaState::default()),
        };
        s.c.set_secrets(vec![key.to_string()]);
        s.media.set_secrets(vec![key.to_string()]);
        s
    }

    /// Changes the least time between requests. Only tests do.
    pub fn with_gap(self, gap: Duration) -> RetroAchievements {
        let gap = if gap.is_zero() { Duration::from_secs(1) } else { gap };
        let c = Client::new("RetroAchievements", self.http.clone(), gap);
        c.set_secrets(vec![self.key.clone()]);
        RetroAchievements { c, ..self }
    }

    /// Changes where the API and the pictures are. Only tests do.
    pub fn with_bases(mut self, base: &str, media_base: &str) -> RetroAchievements {
        self.base = base.to_string();
        self.media_base = media_base.to_string();
        self
    }

    fn get<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, endpoint: &str, q: &[(&str, &str)]) -> Result<T> {
        if self.key.is_empty() {
            return Err(Error::NotSet);
        }
        let mut pairs: Vec<(&str, &str)> = q.to_vec();
        pairs.retain(|(k, _)| *k != "y");
        pairs.push(("y", &self.key));
        self.c.get(ctx, &format!("{}/{}?{}", self.base, endpoint, encode_query(&pairs)))
    }

    /// One console's games and their checksums. A list that can't be refreshed is used as it is.
    fn list(&self, st: &mut RaState, ctx: &Ctx, console: i32) -> Result<Arc<RaList>> {
        if let Some(l) = st.lists.get(&console)
            && age_secs(l.fetched) < RA_LIST_FRESH
        {
            return Ok(l.clone());
        }
        let p = self.dir.join("lists").join(format!("{console}.json"));
        let kept: Option<RaList> = read_kept(&p);
        let have = kept.is_some();
        if let Some(mut k) = kept.clone()
            && age_secs(k.fetched) < RA_LIST_FRESH
        {
            k.index();
            let k = Arc::new(k);
            st.lists.insert(console, k.clone());
            return Ok(k);
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Raw {
            #[serde(rename = "ID")]
            id: i32,
            #[serde(rename = "Title")]
            title: String,
            #[serde(rename = "Points")]
            points: i32,
            #[serde(rename = "NumAchievements")]
            num_achievements: i32,
            #[serde(rename = "Hashes", deserialize_with = "null_default")]
            hashes: Vec<String>,
        }
        // Only games with achievements: the rest have nothing to show.
        let c = console.to_string();
        let raw: Result<Vec<Raw>> = self.get(ctx, "API_GetGameList.php", &[("i", &c), ("f", "1"), ("h", "1")]);
        let raw = match raw {
            Ok(r) => r,
            Err(e) => {
                if let Some(mut k) = kept
                    && have
                    && !e.is_key()
                {
                    k.index();
                    let k = Arc::new(k);
                    st.lists.insert(console, k.clone());
                    return Ok(k);
                }
                return Err(e);
            }
        };
        let mut l = RaList { fetched: OffsetDateTime::now_utc(), ..Default::default() };
        for g in raw {
            if g.id <= 0 {
                continue;
            }
            let mut e = RaListGame { id: g.id, title: line(&g.title), points: g.points, count: g.num_achievements, hashes: Vec::new() };
            for h in g.hashes {
                if RA_HASH_RE.is_match(&h) {
                    e.hashes.push(h);
                }
            }
            l.games.push(e);
        }
        let _ = keep(&p, &l); // if it can't be kept, it's asked for again next time
        l.index();
        let l = Arc::new(l);
        st.lists.insert(console, l.clone());
        Ok(l)
    }

    /// Finds the game a checksum is in these consoles' lists. `NotFound`: it isn't known, or has no
    /// achievements.
    pub fn find_game(&self, ctx: &Ctx, consoles: &[i32], hash: &str) -> Result<(i32, String)> {
        if self.key.is_empty() {
            return Err(Error::NotSet);
        }
        if !RA_HASH_RE.is_match(hash) {
            return Err(Error::NotFound);
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for &c in consoles {
            let l = self.list(&mut st, ctx, c)?;
            if let Some(&i) = l.by_hash.get(hash) {
                return Ok((l.games[i].id, l.games[i].title.clone()));
            }
        }
        Err(Error::NotFound)
    }

    /// One game's achievements, in the order the game lists them.
    pub fn game(&self, ctx: &Ctx, id: i32) -> Result<Arc<RaGame>> {
        if self.key.is_empty() {
            return Err(Error::NotSet);
        }
        if id <= 0 {
            return Err(Error::NotFound);
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(g) = st.games.get(&id)
            && age_secs(g.fetched) < RA_GAME_FRESH
        {
            return Ok(g.clone());
        }
        let p = self.dir.join("games").join(format!("{id}.json"));
        let kept: Option<RaGame> = read_kept::<RaGame>(&p).filter(|k| k.id == id);
        if let Some(k) = &kept
            && age_secs(k.fetched) < RA_GAME_FRESH
        {
            let k = Arc::new(k.clone());
            st.games.insert(id, k.clone());
            return Ok(k);
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Raw {
            #[serde(rename = "ID", deserialize_with = "null_default")]
            id: i32,
            #[serde(rename = "Title", deserialize_with = "null_default")]
            title: String,
            // An object keyed by achievement, or an empty list when there are none.
            #[serde(rename = "Achievements")]
            achievements: serde_json::Value,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Ach {
            #[serde(rename = "ID")]
            id: i32,
            #[serde(rename = "Title")]
            title: String,
            #[serde(rename = "Description")]
            description: String,
            #[serde(rename = "Points")]
            points: i32,
            #[serde(rename = "BadgeName")]
            badge_name: String,
            #[serde(rename = "DisplayOrder")]
            display_order: i32,
        }
        let i = id.to_string();
        let mut err: Option<Error> = None;
        let mut raw = Raw::default();
        match self.get::<Raw>(ctx, "API_GetGameExtended.php", &[("i", &i)]) {
            Ok(r) => raw = r,
            Err(e) => err = Some(e),
        }
        if err.is_none() && raw.id != id {
            err = Some(Error::NotFound); // it answers an unknown game with an empty one
        }
        let mut list: Vec<Ach> = Vec::new();
        if err.is_none()
            && let serde_json::Value::Object(m) = &raw.achievements
        {
            for (_, v) in m.iter() {
                match serde_json::from_value::<Ach>(v.clone()) {
                    Ok(a) => list.push(a),
                    Err(_) => {
                        err = Some(Error::other("RetroAchievements sent achievements that couldn't be read"));
                        break;
                    }
                }
            }
        }
        if let Some(e) = err {
            if let Some(k) = kept
                && !e.is_key()
                && !e.is_not_found()
            {
                let k = Arc::new(k);
                st.games.insert(id, k.clone());
                return Ok(k);
            }
            return Err(e);
        }
        let mut g = RaGame { id, title: line(&raw.title), fetched: OffsetDateTime::now_utc(), ..Default::default() };
        for a in list {
            if a.id <= 0 {
                continue;
            }
            let badge = if valid_badge(&a.badge_name) { a.badge_name.clone() } else { String::new() };
            g.achievements.push(RaAchievement {
                id: a.id,
                title: line(&a.title),
                description: line(&a.description),
                points: a.points.max(0),
                badge,
                order: a.display_order,
            });
            g.points += a.points.max(0);
        }
        g.achievements.sort_by(|a, b| a.order.cmp(&b.order).then(a.id.cmp(&b.id)));
        let _ = keep(&p, &g);
        let g = Arc::new(g);
        st.games.insert(id, g.clone());
        Ok(g)
    }

    /// The greyed-out picture of an achievement not yet earned, as PNG. Pictures are kept on disk:
    /// one with this name never changes.
    pub fn badge(&self, ctx: &Ctx, name: &str) -> Result<Vec<u8>> {
        if !valid_badge(name) {
            return Err(Error::NotFound);
        }
        let p = self.dir.join("badges").join(format!("{name}_lock.png"));
        if let Ok(b) = fs::read(&p)
            && b.starts_with(PNG_MAGIC)
        {
            return Ok(b);
        }
        let mut req = Request::get(format!("{}/Badge/{}_lock.png", self.media_base, name));
        let b = self.media.read(ctx, &mut req, RA_BADGE_MAX + 1)?;
        if b.len() > RA_BADGE_MAX || !b.starts_with(PNG_MAGIC) {
            return Err(Error::other("RetroAchievements sent something that isn't a badge"));
        }
        let _ = keep_bytes(&p, &b); // if it can't be kept, it's fetched again next time
        Ok(b)
    }
}

/// Reads a kept JSON file, or none if it isn't there or isn't one.
pub(crate) fn read_kept<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    let b = fs::read(p).ok()?;
    serde_json::from_slice(&b).ok()
}

/// Writes a value as JSON, whole or not at all.
pub(crate) fn keep<T: Serialize>(p: &Path, v: &T) -> std::io::Result<()> {
    let b = serde_json::to_vec(v).map_err(std::io::Error::other)?;
    keep_bytes(p, &b)
}

/// Writes a file whole or not at all, so a reader never sees half of one.
pub(crate) fn keep_bytes(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let dir = p.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = tempname(dir);
    let r = fs::write(&tmp, b).and_then(|_| fs::rename(&tmp, p));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

fn tempname(dir: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    dir.join(format!(".keep-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

impl Source for RetroAchievements {
    fn about(&self) -> About {
        About {
            id: "retroachievements".into(),
            name: "RetroAchievements".into(),
            site: "https://retroachievements.org".into(),
            why: "Lists each game's achievements, found by the exact game file, to show with the game. They aren't earned or tracked yet.".into(),
            gives: vec!["achievements".into()],
            fields: vec![KeyField { setting: "retroAchievementsKey".into(), label: "Web API key".into(), hint: String::new() }],
            key_url: "https://retroachievements.org/settings".into(),
            cost: "Free".into(),
            steps: vec![
                "Make a free account at retroachievements.org, or sign in.".into(),
                "Open Settings, and find Authentication (Web API key).".into(),
                "Copy the Web API key below.".into(),
            ],
            limit: "No published limit. This server asks at most once a second, keeps each console's list of games for a week and each game's achievements for three days.".into(),
            sends: "Console and game numbers. Checksums of your games are matched on this server and never sent".into(),
            credit: "Achievements from RetroAchievements.org".into(),
            license: "RetroAchievements' terms of use".into(),
            ..Default::default()
        }
    }

    /// This source isn't asked about games that way.
    fn lookup(&self, _ctx: &Ctx, _q: &Query) -> Result<Info> {
        Err(Error::NotFound)
    }

    fn search(&self, _ctx: &Ctx, _console: &str, _title: &str) -> Result<Vec<Candidate>> {
        Ok(Vec::new())
    }

    fn fetch(&self, _ctx: &Ctx, _console: &str, _id: &str) -> Result<Info> {
        Err(Error::NotFound)
    }

    /// With the smallest thing its API answers.
    fn test(&self, ctx: &Ctx) -> Result<String> {
        if self.key.is_empty() {
            return Err(Error::NotSet);
        }
        let out: Vec<serde_json::Value> = self.get(ctx, "API_GetConsoleIDs.php", &[("g", "1")])?;
        if out.is_empty() {
            return Err(Error::other("RetroAchievements answered with no consoles"));
        }
        Ok("RetroAchievements accepted the key.".into())
    }

    fn sidecar(&self) -> bool {
        true
    }
}
