//! Wikidata for the facts (public domain) and Wikipedia for the summaries (CC BY-SA 4.0, credited
//! on the game's page). No key is needed, and no pictures come from here.
//!
//! Asked one game at a time this would take three requests a game, for hours. Instead a console's
//! whole list of games comes in one query and is matched here; then facts are fetched 50 games a
//! request and summaries 20 games a request, one request at a time.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{Client, clean_date, encode_query, line, lines, null_default as nd, path_escape, text};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::http::{Http, Request};
use crate::lazy::lazy_re;
use crate::names::{best, english_name, name_confidence, name_key, name_score, native_name, words};
use crate::platforms::platform;
use crate::types::*;

/// The Wikidata and Wikipedia source. (The name Wikidata is taken by the film one elsewhere.)
pub struct WikidataSource {
    dir: PathBuf,
    query: String,
    api: String,
    wikipedia: String,
    c: Client,
    state: Mutex<WdState>,
}

#[derive(Default)]
struct WdState {
    console: String,
    list: Option<Arc<WdList>>,
    prepared: HashMap<String, Info>,
    labels: HashMap<String, String>,
}

/// One row of a console's list.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WdGame {
    /// The item's id.
    pub id: String,
    /// Its English label.
    pub label: String,
    /// Its Wikipedia article's title, if it has one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub wiki: String,
}

pub(crate) struct WdList {
    games: Vec<WdGame>,
    by_key: HashMap<String, Vec<i32>>,
    keys: Vec<String>,
    by_w: HashMap<String, Vec<i32>>,
}

fn build_wd_list(games: Vec<WdGame>) -> WdList {
    let mut l = WdList { games: Vec::new(), by_key: HashMap::new(), keys: Vec::new(), by_w: HashMap::new() };
    let add = |l: &mut WdList, name: &str, i: i32| {
        let k = name_key(name);
        if k.is_empty() {
            return;
        }
        if !l.by_key.contains_key(&k) {
            let ki = l.keys.len() as i32;
            l.keys.push(k.clone());
            for w in k.split_whitespace() {
                l.by_w.entry(w.to_string()).or_default().push(ki);
            }
        }
        l.by_key.entry(k).or_default().push(i);
    };
    for (i, g) in games.iter().enumerate() {
        add(&mut l, &g.label, i as i32);
        // An article's title can differ, as in "Name (video game)".
        if !g.wiki.is_empty() && !g.wiki.eq_ignore_ascii_case(&g.label) {
            add(&mut l, &g.wiki, i as i32);
        }
    }
    l.games = games;
    l
}

impl WdList {
    /// Matches a name against the list.
    fn find(&self, title: &str) -> Option<(&WdGame, i32)> {
        if let Some(ids) = self.by_key.get(&name_key(title))
            && !ids.is_empty()
        {
            return Some((&self.games[ids[0] as usize], 100));
        }
        let mut shared: HashMap<i32, i32> = HashMap::new();
        for w in words(title) {
            if let Some(list) = self.by_w.get(&w)
                && list.len() < 500
            {
                for k in list {
                    *shared.entry(*k).or_insert(0) += 1;
                }
            }
        }
        let mut pairs: Vec<(i32, i32)> = shared.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        pairs.truncate(80);
        let (mut best_k, mut best_score) = (-1i32, 0);
        for (k, _) in pairs {
            let sc = name_score(title, &self.keys[k as usize]);
            if sc > best_score {
                best_k = k;
                best_score = sc;
            }
        }
        if best_k < 0 {
            return None;
        }
        Some((&self.games[self.by_key[&self.keys[best_k as usize]][0] as usize], best_score))
    }
}

/// How long a console's list is kept before fetching it again.
const WD_LIST_FRESH: Duration = Duration::from_secs(90 * 24 * 3600);

lazy_re!(QID_RE, r"^Q[0-9]+$");
lazy_re!(REVIEW_RE, r"^[\t\n\x0C\r ]*([0-9]+(?:\.[0-9]+)?)[\t\n\x0C\r ]*/[\t\n\x0C\r ]*([0-9]+(?:\.[0-9]+)?)[\t\n\x0C\r ]*$");
lazy_re!(PERCENT_RE, r"^[\t\n\x0C\r ]*([0-9]+(?:\.[0-9]+)?)[\t\n\x0C\r ]*%[\t\n\x0C\r ]*$");
lazy_re!(DIGITS_RE, r"[0-9]+\+?");

// ---------------------------------------------------------------- entities

#[derive(Default, Clone)]
struct WdValue {
    id: String,
    time: String,
    amount: String,
    // A monolingual text's, such as a title.
    text: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct WdDatavalue {
    #[serde(deserialize_with = "nd")]
    value: Value,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct WdSnak {
    #[serde(deserialize_with = "nd")]
    datavalue: WdDatavalue,
}

impl WdSnak {
    fn value(&self) -> WdValue {
        let mut v = WdValue::default();
        match &self.datavalue.value {
            Value::Object(m) => {
                let g = |k: &str| m.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                v.id = g("id");
                v.time = g("time");
                v.amount = g("amount");
                v.text = g("text");
            }
            Value::String(s) => v.amount = s.clone(),
            _ => {}
        }
        v
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct WdClaim {
    #[serde(deserialize_with = "nd")]
    mainsnak: WdSnak,
    #[serde(deserialize_with = "nd")]
    rank: String,
    #[serde(deserialize_with = "nd")]
    qualifiers: HashMap<String, Vec<WdSnak>>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct WdVal {
    #[serde(deserialize_with = "nd")]
    value: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct WdSite {
    #[serde(deserialize_with = "nd")]
    title: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub(crate) struct WdEntityData {
    #[serde(deserialize_with = "nd")]
    id: String,
    #[serde(deserialize_with = "nd")]
    labels: HashMap<String, WdVal>,
    #[serde(deserialize_with = "nd")]
    sitelinks: HashMap<String, WdSite>,
    #[serde(deserialize_with = "nd")]
    claims: HashMap<String, Vec<WdClaim>>,
}

impl WdEntityData {
    fn label(&self, lang: &str) -> &str {
        self.labels.get(lang).map(|v| v.value.as_str()).unwrap_or("")
    }
    fn wiki(&self) -> &str {
        self.sitelinks.get("enwiki").map(|v| v.title.as_str()).unwrap_or("")
    }
    fn claims(&self, p: &str) -> &[WdClaim] {
        self.claims.get(p).map(|v| v.as_slice()).unwrap_or(&[])
    }
}

const WD_PUBLISHED: &str = "P577";
const WD_DEVELOPER: &str = "P178";
const WD_PUBLISHER: &str = "P123";
const WD_GENRE: &str = "P136";
const WD_MODE: &str = "P404";
const WD_SERIES: &str = "P179";
const WD_REVIEW: &str = "P444";
const WD_REVIEW_BY: &str = "P447";
const WD_ESRB: &str = "P852";
const WD_PEGI: &str = "P908";
const WD_CERO: &str = "P853";
const WD_USK: &str = "P914";
const WD_SINGLE_PLAY: &str = "Q208189";
// A work's title, and a thing's name in its own language: the original's.
const WD_TITLE: &str = "P1476";
const WD_NATIVE_LABEL: &str = "P1705";

/// Lists the items an entity's facts point at.
fn referenced(e: &WdEntityData) -> Vec<String> {
    let mut out = Vec::new();
    for p in [WD_DEVELOPER, WD_PUBLISHER, WD_GENRE, WD_SERIES, WD_ESRB, WD_PEGI, WD_CERO, WD_USK] {
        for c in e.claims(p).iter().take(6) {
            let id = c.mainsnak.value().id;
            if !id.is_empty() {
                out.push(id);
            }
        }
    }
    for c in e.claims(WD_REVIEW).iter().take(12) {
        for q in c.qualifiers.get(WD_REVIEW_BY).map(|v| v.as_slice()).unwrap_or(&[]) {
            let id = q.value().id;
            if !id.is_empty() {
                out.push(id);
            }
        }
    }
    out
}

/// Reads "8/10", "92/100" or "85%" as a score out of 100. Other marks, such as a letter grade,
/// aren't worth guessing at.
pub fn parse_review(s: &str) -> f64 {
    if let Some(m) = REVIEW_RE.captures(s) {
        let a: f64 = m[1].parse().unwrap_or(0.0);
        let b: f64 = m[2].parse().unwrap_or(0.0);
        if b > 0.0 && a <= b {
            return crate::igdb::round1(a / b * 100.0);
        }
    }
    if let Some(m) = PERCENT_RE.captures(s) {
        let a: f64 = m[1].parse().unwrap_or(0.0);
        if a <= 100.0 {
            return crate::igdb::round1(a);
        }
    }
    0.0
}

/// Reads an age rating from its item's name, which spells it out: "PEGI 12", "CERO A", "Teen",
/// "Everyone 10+".
fn wd_age(system: &str, label: &str) -> Option<AgeRating> {
    let l = label.trim();
    match system {
        "ESRB" => {
            let l = l.strip_prefix("ESRB").unwrap_or(l);
            let l = l.strip_prefix(':').unwrap_or(l).trim();
            let v = match l.to_lowercase().as_str() {
                "early childhood" => "EC",
                "everyone" => "E",
                "everyone 10+" => "E10+",
                "teen" => "T",
                "mature" | "mature 17+" => "M",
                "adults only" | "adults only 18+" => "AO",
                "kids to adults" => "KA",
                _ => l,
            };
            crate::ages::new_age("ESRB", v)
        }
        "CERO" => {
            for w in l.split_whitespace() {
                if w.len() == 1 {
                    return crate::ages::new_age("CERO", w);
                }
            }
            None
        }
        _ => crate::ages::new_age(system, DIGITS_RE.find(l).map(|m| m.as_str()).unwrap_or("")),
    }
}

fn wd_date(t: &str) -> String {
    let t = t.strip_prefix('+').unwrap_or(t);
    if t.len() < 10 || !t.is_char_boundary(10) {
        return String::new();
    }
    let mut d = &t[..10];
    d = d.strip_suffix("-00").unwrap_or(d);
    d = d.strip_suffix("-00").unwrap_or(d);
    clean_date(d)
}

/// Leaves out what's been marked deprecated, and prefers the preferred.
fn best_claims(list: &[WdClaim]) -> Vec<&WdClaim> {
    let out: Vec<&WdClaim> = list.iter().filter(|c| c.rank == "preferred").collect();
    if !out.is_empty() {
        return out;
    }
    list.iter().filter(|c| c.rank != "deprecated").collect()
}

/// Capitalises a genre's name, as Wikidata keeps them in lower case.
fn title_words(s: &str) -> String {
    s.split_whitespace()
        .map(|w| if w.as_bytes()[0].is_ascii_lowercase() { format!("{}{}", w[..1].to_uppercase(), &w[1..]) } else { w.to_string() })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct WdSearchHit {
    #[serde(deserialize_with = "nd")]
    id: String,
    #[serde(deserialize_with = "nd")]
    label: String,
    #[serde(deserialize_with = "nd")]
    description: String,
}

impl WikidataSource {
    /// The source, keeping each console's list in `dir`.
    pub fn new(http: Arc<dyn Http>, dir: impl Into<PathBuf>) -> WikidataSource {
        WikidataSource {
            dir: dir.into(),
            query: "https://query.wikidata.org/sparql".into(),
            api: "https://www.wikidata.org/w/api.php".into(),
            wikipedia: "https://en.wikipedia.org/w/api.php".into(),
            c: Client::new("Wikidata", http, Duration::from_secs(1)),
            state: Mutex::new(WdState::default()),
        }
    }

    /// Changes the least time between requests. Only tests do.
    pub fn with_gap(self, gap: Duration) -> WikidataSource {
        self.c.gate().set_gap(gap);
        self
    }

    /// Changes where the query service and the two APIs are. Only tests do.
    pub fn with_urls(mut self, query: &str, api: &str, wikipedia: &str) -> WikidataSource {
        self.query = query.to_string();
        self.api = api.to_string();
        self.wikipedia = wikipedia.to_string();
        self
    }

    fn st(&self) -> std::sync::MutexGuard<'_, WdState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Gets a console's list, from disk if it's recent. Failing to refresh an old one isn't a
    /// problem.
    pub(crate) fn get_list(&self, ctx: &Ctx, console: &str) -> Result<Arc<WdList>> {
        {
            let st = self.st();
            if st.console == console
                && let Some(l) = &st.list
            {
                return Ok(l.clone());
            }
        }
        let p = platform(console).filter(|p| !p.wikidata.is_empty() && console != "pc").ok_or(Error::NotFound)?;
        let file = self.dir.join(format!("{console}.json"));
        let stat = fs::metadata(&file);
        let mut cached: Vec<WdGame> = Vec::new();
        if stat.is_ok()
            && let Ok(b) = fs::read(&file)
        {
            cached = serde_json::from_slice(&b).unwrap_or_default();
        }
        let mut games = cached.clone();
        let old = match &stat {
            Ok(m) => m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|a| a > WD_LIST_FRESH),
            Err(_) => true,
        };
        if old || cached.is_empty() {
            match self.query_list(ctx, p.wikidata) {
                Ok(fresh) => {
                    if !self.dir.as_os_str().is_empty()
                        && fs::create_dir_all(&self.dir).is_ok()
                        && let Ok(b) = serde_json::to_vec(&fresh)
                    {
                        let _ = fs::write(&file, b);
                    }
                    games = fresh;
                }
                Err(e) if cached.is_empty() => return Err(e),
                Err(_) => {}
            }
        }
        let l = Arc::new(build_wd_list(games));
        let mut st = self.st();
        st.console = console.to_string();
        st.list = Some(l.clone());
        st.prepared = HashMap::new();
        Ok(l)
    }

    fn query_list(&self, ctx: &Ctx, qids: &[&str]) -> Result<Vec<WdGame>> {
        let vals: Vec<String> = qids.iter().map(|q| format!("wd:{q}")).collect();
        // This form works on the query service's next version too, which has no label service.
        let query = format!(
            "PREFIX wd: <http://www.wikidata.org/entity/> PREFIX wdt: <http://www.wikidata.org/prop/direct/> PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#> PREFIX schema: <http://schema.org/> SELECT ?game ?gameLabel ?wiki WHERE {{ VALUES ?p {{ {} }} ?game wdt:P31 wd:Q7889 ; wdt:P400 ?p . OPTIONAL {{ ?game rdfs:label ?en . FILTER(LANG(?en) = \"en\") }} OPTIONAL {{ ?game rdfs:label ?mul . FILTER(LANG(?mul) = \"mul\") }} BIND(COALESCE(?en, ?mul) AS ?gameLabel) OPTIONAL {{ ?art schema:about ?game ; schema:isPartOf <https://en.wikipedia.org/> ; schema:name ?wiki . }} }}",
            vals.join(" ")
        );
        let mut req = Request::post(self.query.clone(), encode_query(&[("query", &query), ("format", "json")]).into_bytes());
        req.set_header("Content-Type", "application/x-www-form-urlencoded");
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct V {
            #[serde(deserialize_with = "nd")]
            value: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct B {
            #[serde(deserialize_with = "nd")]
            game: V,
            #[serde(rename = "gameLabel", deserialize_with = "nd")]
            label: V,
            #[serde(deserialize_with = "nd")]
            wiki: V,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct R {
            #[serde(deserialize_with = "nd")]
            bindings: Vec<B>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Out {
            #[serde(deserialize_with = "nd")]
            results: R,
        }
        let out: Out = self.c.json(ctx, &mut req)?;
        let mut seen = HashSet::new();
        let mut games = Vec::with_capacity(out.results.bindings.len());
        for b in out.results.bindings {
            let id = b.game.value.rsplit('/').next().unwrap_or("").to_string();
            if !QID_RE.is_match(&id) || seen.contains(&id) || b.label.value == id {
                continue;
            }
            seen.insert(id.clone());
            games.push(WdGame { id, label: line(&b.label.value), wiki: line(&b.wiki.value) });
        }
        Ok(games)
    }

    /// Calls the Wikimedia API, leaving it alone when it says it's busy.
    fn api<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, base: &str, q: &[(&str, &str)]) -> Result<T> {
        let mut pairs = q.to_vec();
        pairs.push(("format", "json"));
        pairs.push(("maxlag", "5"));
        let began = Instant::now();
        let raw: Value = self.c.get(ctx, &format!("{}?{}", base, encode_query(&pairs)))?;
        // Wikimedia's rule for robots: after a slow answer, give it a rest.
        if began.elapsed() > Duration::from_secs(1) {
            self.c.gate().delay(Duration::from_secs(5));
        }
        if let Some(e) = raw.get("error").filter(|e| !e.is_null()) {
            let code = e.get("code").and_then(|c| c.as_str()).unwrap_or("");
            if code == "maxlag" {
                return Err(Error::RateLimited(self.c.gate().pause(Duration::from_secs(60), "Wikidata is busy")));
            }
            return Err(Error::Other(format!("Wikidata said: {}", line(code))));
        }
        serde_json::from_value(raw).map_err(|e| Error::other(e.to_string()))
    }

    fn entities(&self, ctx: &Ctx, ids: &[String], props: &str) -> (HashMap<String, WdEntityData>, Option<Error>) {
        let mut out = HashMap::new();
        for chunk in ids.chunks(50) {
            #[derive(Deserialize, Default)]
            #[serde(default)]
            struct Res {
                #[serde(deserialize_with = "nd")]
                entities: HashMap<String, WdEntityData>,
            }
            let joined = chunk.join("|");
            let q = [("action", "wbgetentities"), ("ids", &joined), ("props", props), ("languages", "en|mul"), ("sitefilter", "enwiki")];
            match self.api::<Res>(ctx, &self.api, &q) {
                Ok(r) => out.extend(r.entities),
                Err(e) => return (out, Some(e)),
            }
        }
        (out, None)
    }

    /// Gets names for items facts point at. Publishers and genres repeat a lot, so they're
    /// remembered.
    fn labels_for(&self, ctx: &Ctx, ids: &[String]) {
        let mut seen = HashSet::new();
        let mut need = Vec::new();
        {
            let st = self.st();
            for id in ids {
                if !st.labels.contains_key(id) && seen.insert(id.clone()) && QID_RE.is_match(id) {
                    need.push(id.clone());
                }
            }
        }
        if need.is_empty() {
            return;
        }
        let (got, err) = self.entities(ctx, &need, "labels");
        if err.is_some() && got.is_empty() {
            return;
        }
        let mut st = self.st();
        for (id, e) in got {
            let l = e.label("en");
            let v = if !l.is_empty() { l.to_string() } else { e.label("mul").to_string() };
            st.labels.insert(id, v);
        }
    }

    fn label(&self, id: &str) -> String {
        self.st().labels.get(id).cloned().unwrap_or_default()
    }

    pub(crate) fn info(&self, e: &WdEntityData) -> Info {
        let mut inf = Info {
            id: e.id.clone(),
            title: line(e.label("en")),
            url: format!("https://www.wikidata.org/wiki/{}", e.id),
            ..Default::default()
        };
        if inf.title.is_empty() {
            inf.title = line(e.label("mul"));
        }
        // The English label is the English name. The game's own is its title or native label, when
        // that is written in a script of its own: those are the original's, where a label in
        // another language may be a translation.
        inf.english = english_name(e.label("en"));
        for p in [WD_TITLE, WD_NATIVE_LABEL] {
            for c in best_claims(e.claims(p)) {
                let n = native_name(&c.mainsnak.value().text);
                if !n.is_empty() && inf.native.is_empty() {
                    inf.native = n;
                }
            }
        }
        if !e.wiki().is_empty() {
            inf.url = format!("https://en.wikipedia.org/wiki/{}", path_escape(&e.wiki().replace(' ', "_")));
        }
        let mut earliest = String::new();
        for c in best_claims(e.claims(WD_PUBLISHED)) {
            let d = wd_date(&c.mainsnak.value().time);
            if !d.is_empty() && (earliest.is_empty() || d < earliest) {
                earliest = d;
            }
        }
        inf.released = earliest;
        let first = |p: &str| -> String {
            for c in best_claims(e.claims(p)) {
                let l = self.label(&c.mainsnak.value().id);
                if !l.is_empty() {
                    return line(&l);
                }
            }
            String::new()
        };
        inf.developer = first(WD_DEVELOPER);
        inf.publisher = first(WD_PUBLISHER);
        inf.franchise = first(WD_SERIES);
        let mut genres = Vec::new();
        for c in best_claims(e.claims(WD_GENRE)) {
            let l = self.label(&c.mainsnak.value().id);
            if !l.is_empty() {
                let t = l.strip_suffix(" video game").unwrap_or(&l);
                let t = t.strip_suffix(" game").unwrap_or(t);
                genres.push(title_words(t));
            }
        }
        inf.genres = lines(&genres, 8);
        let modes = best_claims(e.claims(WD_MODE));
        if modes.len() == 1 && modes[0].mainsnak.value().id == WD_SINGLE_PLAY {
            inf.players = 1;
        }
        for (p, name) in [(WD_ESRB, "ESRB"), (WD_PEGI, "PEGI"), (WD_CERO, "CERO"), (WD_USK, "USK")] {
            for c in best_claims(e.claims(p)) {
                if let Some(r) = wd_age(name, &self.label(&c.mainsnak.value().id)) {
                    inf.ages.push(r);
                    break;
                }
            }
        }
        let mut seen: HashSet<String> = HashSet::new();
        for c in best_claims(e.claims(WD_REVIEW)) {
            let v = parse_review(&c.mainsnak.value().amount);
            if v <= 0.0 {
                continue;
            }
            for q in c.qualifiers.get(WD_REVIEW_BY).map(|v| v.as_slice()).unwrap_or(&[]) {
                let by = line(&self.label(&q.value().id));
                if !by.is_empty() && !seen.contains(&by) && seen.len() < 6 {
                    seen.insert(by.clone());
                    inf.scores.push(Score { source: by, kind: "critic".into(), value: v, ..Default::default() });
                    break;
                }
            }
        }
        inf
    }

    /// Gets articles' first paragraphs, twenty a request.
    fn summaries(&self, ctx: &Ctx, titles: &[String]) -> HashMap<String, String> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Ft {
            #[serde(deserialize_with = "nd")]
            from: String,
            #[serde(deserialize_with = "nd")]
            to: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Page {
            #[serde(deserialize_with = "nd")]
            title: String,
            #[serde(deserialize_with = "nd")]
            extract: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Q {
            #[serde(deserialize_with = "nd")]
            normalized: Vec<Ft>,
            #[serde(deserialize_with = "nd")]
            redirects: Vec<Ft>,
            #[serde(deserialize_with = "nd")]
            pages: Vec<Page>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Res {
            #[serde(deserialize_with = "nd")]
            query: Q,
        }
        let mut out = HashMap::new();
        for chunk in titles.chunks(20) {
            let joined = chunk.join("|");
            let q = [
                ("action", "query"),
                ("prop", "extracts"),
                ("exintro", "1"),
                ("explaintext", "1"),
                ("exlimit", "max"),
                ("redirects", "1"),
                ("formatversion", "2"),
                ("titles", &joined),
            ];
            let Ok(res) = self.api::<Res>(ctx, &self.wikipedia, &q) else { return out };
            let mut back: HashMap<String, String> = HashMap::new();
            for m in &res.query.normalized {
                back.insert(m.to.clone(), m.from.clone());
            }
            for m in &res.query.redirects {
                let from = back.get(&m.from).cloned().unwrap_or_else(|| m.from.clone());
                back.insert(m.to.clone(), from);
            }
            for p in res.query.pages {
                let name = back.get(&p.title).cloned().unwrap_or(p.title);
                out.insert(name, text(&p.extract));
            }
        }
        out
    }

    /// Gets facts and summaries for several games.
    fn fetch_many(&self, ctx: &Ctx, ids: &[String]) -> (HashMap<String, Info>, Option<Error>) {
        let (got, err) = self.entities(ctx, ids, "labels|sitelinks|claims");
        if got.is_empty() {
            return (HashMap::new(), err);
        }
        let (mut refs, mut titles) = (Vec::new(), Vec::new());
        for e in got.values() {
            refs.extend(referenced(e));
            if !e.wiki().is_empty() {
                titles.push(e.wiki().to_string());
            }
        }
        self.labels_for(ctx, &refs);
        let texts = self.summaries(ctx, &titles);
        let mut out = HashMap::new();
        for (id, e) in &got {
            let mut inf = self.info(e);
            inf.description = texts.get(e.wiki()).cloned().unwrap_or_default();
            out.insert(id.clone(), inf);
        }
        (out, err)
    }

    pub(crate) fn search_names(&self, ctx: &Ctx, title: &str) -> Result<Vec<WdSearchHit>> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Res {
            #[serde(deserialize_with = "nd")]
            search: Vec<WdSearchHit>,
        }
        let q = [("action", "wbsearchentities"), ("search", title), ("language", "en"), ("type", "item"), ("limit", "15")];
        let res: Res = self.api(ctx, &self.api, &q)?;
        Ok(res
            .search
            .into_iter()
            .filter(|r| {
                let d = r.description.to_lowercase();
                d.contains("video game")
                    && !d.contains("series")
                    && !d.contains("franchise")
                    && !d.contains("character")
                    && !d.contains("company")
            })
            .collect())
    }

    /// For games on something with too many games for one list: a PC.
    fn lookup_by_search(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        let hits = self.search_names(ctx, &q.title)?;
        let names: Vec<&str> = hits.iter().map(|h| h.label.as_str()).collect();
        let (i, score) = best(&q.title, &names);
        if i < 0 || score < ACCEPT_SCORE {
            return Err(Error::NotFound);
        }
        let id = hits[i as usize].id.clone();
        let (mut got, err) = self.fetch_many(ctx, std::slice::from_ref(&id));
        if got.is_empty()
            && let Some(e) = err
        {
            return Err(e);
        }
        let mut inf = got.remove(&id).ok_or(Error::NotFound)?;
        inf.method = METHOD_NAME.into();
        inf.confidence = name_confidence(score);
        Ok(inf)
    }
}

impl Source for WikidataSource {
    fn about(&self) -> About {
        About {
            id: "wikidata".into(),
            name: "Wikidata and Wikipedia".into(),
            site: "https://www.wikidata.org".into(),
            why: "Plain-language summaries, who made a game, and some review scores and age ratings, with no account.".into(),
            gives: ["description", "dates", "developer", "publisher", "genres", "critic score", "age ratings"].map(String::from).to_vec(),
            fields: vec![],
            cost: "Free, no account".into(),
            limit: "No fixed limit for reads. This server asks one thing at a time, once a second, in large batches.".into(),
            sends: "Which console you have games for, and the names of games it matches".into(),
            credit: "Facts from Wikidata; summaries from Wikipedia".into(),
            license: "Wikidata: CC0. Wikipedia text: CC BY-SA 4.0".into(),
            ..Default::default()
        }
    }

    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info> {
        let l = match self.get_list(ctx, &q.console) {
            Ok(l) => Some(l),
            Err(Error::NotFound) => None,
            Err(e) => return Err(e),
        };
        let Some(l) = l else { return self.lookup_by_search(ctx, q) };
        let (id, score) = match l.find(&q.title) {
            Some((g, s)) if s >= ACCEPT_SCORE => (g.id.clone(), s),
            _ => return Err(Error::NotFound),
        };
        let prepared = self.st().prepared.get(&id).cloned();
        let mut inf = match prepared {
            Some(i) => i,
            None => {
                let (mut got, err) = self.fetch_many(ctx, std::slice::from_ref(&id));
                if got.is_empty()
                    && let Some(e) = err
                {
                    return Err(e);
                }
                got.remove(&id).ok_or(Error::NotFound)?
            }
        };
        inf.method = METHOD_NAME.into();
        inf.confidence = name_confidence(score);
        Ok(inf)
    }

    fn search(&self, ctx: &Ctx, _console: &str, title: &str) -> Result<Vec<Candidate>> {
        let hits = self.search_names(ctx, title)?;
        Ok(hits
            .iter()
            .map(|h| Candidate {
                source: "wikidata".into(),
                id: h.id.clone(),
                title: line(&h.label),
                score: name_score(title, &h.label),
                ..Default::default()
            })
            .collect())
    }

    fn fetch(&self, ctx: &Ctx, _console: &str, id: &str) -> Result<Info> {
        if !QID_RE.is_match(id) {
            return Err(Error::NotFound);
        }
        let (mut got, err) = self.fetch_many(ctx, &[id.to_string()]);
        if got.is_empty()
            && let Some(e) = err
        {
            return Err(e);
        }
        let mut inf = got.remove(id).ok_or(Error::NotFound)?;
        inf.method = METHOD_MANUAL.into();
        inf.confidence = 100;
        Ok(inf)
    }

    fn test(&self, ctx: &Ctx) -> Result<String> {
        self.search_names(ctx, "Wikipedia")?;
        Ok("Wikidata can be reached.".into())
    }

    /// Everything the batch's games will need, in as few requests as it takes.
    fn prepare(&self, ctx: &Ctx, console: &str, qs: &[Query]) -> Result<()> {
        let l = match self.get_list(ctx, console) {
            Ok(l) => l,
            Err(Error::NotFound) => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut want = Vec::new();
        let mut seen = HashSet::new();
        {
            let st = self.st();
            for q in qs {
                if let Some((g, score)) = l.find(&q.title)
                    && score >= ACCEPT_SCORE
                    && !seen.contains(&g.id)
                    && !st.prepared.contains_key(&g.id)
                {
                    seen.insert(g.id.clone());
                    want.push(g.id.clone());
                }
            }
        }
        if want.is_empty() {
            return Ok(());
        }
        let (got, err) = self.fetch_many(ctx, &want);
        let mut st = self.st();
        if st.prepared.len() > 2000 {
            st.prepared = HashMap::new();
        }
        st.prepared.extend(got);
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn is_preparer(&self) -> bool {
        true
    }
}
