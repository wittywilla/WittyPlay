//! Logos through Wikidata (CC0) and Wikimedia Commons.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::{LOGO_CONSOLE, LOGO_GAME_STUDIO, LogoCandidate, LogoError, LogoSource, MAX_LOGO_BYTES, brand_key};
use crate::client::{MAX_ANSWER, USER_AGENT, decode, encode_query, null_default as nd};
use crate::ctx::Ctx;
use crate::http::{Http, Request};
use crate::lazy::lazy_re;

pub(crate) const WIKIDATA_API: &str = "https://www.wikidata.org/w/api.php";
pub(crate) const COMMONS_API: &str = "https://commons.wikimedia.org/w/api.php";
const WD_LOGO_IMAGE: &str = "P154";
const WD_ICON: &str = "P2910";
/// "language of work": a logo's language, where it has one.
const WD_LANGUAGE: &str = "P407";
pub(crate) const WD_ENGLISH: &str = "Q1860";
/// Wikidata's "image": a Commons file, a photo of the thing.
pub(crate) const WD_IMAGE: &str = "P18";

/// What an entity's short description has to say to be the right sort of thing. A film called the
/// same as a studio has a picture too, and it isn't a logo.
pub(crate) fn logo_kind_words(kind: &str) -> &'static [&'static str] {
    match kind {
        LOGO_CONSOLE => &["console", "handheld", "video game", "game system", "gaming", "computer", "system"],
        LOGO_GAME_STUDIO => &["video game", "game", "developer", "publisher", "company", "studio", "entertainment", "software"],
        _ => &[],
    }
}

/// What rules an entity out.
pub(crate) const LOGO_NOT_WORDS: &[&str] = &[
    "album",
    "song",
    "single",
    "given name",
    "family name",
    "surname",
    "disambiguation",
    "human",
    "actor",
    "actress",
    "singer",
    "episode",
    "novel",
    "book",
    "character",
    "painting",
];

/// One request at a time with a short gap, as the Wikimedia API asks.
static WIKI_NEXT: Mutex<Option<Instant>> = Mutex::new(None);

/// Finds logos through Wikidata (CC0), which says which picture is a company's logo, on Wikimedia
/// Commons, where every file states its licence and only freely licensed or public domain files
/// are allowed. Only files whose licence allows this use are taken. A company's trademark in its
/// logo is a separate matter, which the rights notice beside logos says.
pub struct WikimediaLogos {
    http: Arc<dyn Http>,
    pub(crate) wikidata_api: String,
    pub(crate) commons_api: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Search {
    #[serde(deserialize_with = "nd")]
    search: Vec<SearchHit>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SearchHit {
    #[serde(deserialize_with = "nd")]
    id: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct Val {
    #[serde(deserialize_with = "nd")]
    pub(crate) value: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct Entity {
    #[serde(deserialize_with = "nd")]
    pub(crate) labels: HashMap<String, Val>,
    #[serde(deserialize_with = "nd")]
    pub(crate) aliases: HashMap<String, Vec<Val>>,
    #[serde(deserialize_with = "nd")]
    pub(crate) descriptions: HashMap<String, Val>,
    #[serde(deserialize_with = "nd")]
    pub(crate) claims: HashMap<String, Vec<LogoClaim>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct Entities {
    #[serde(deserialize_with = "nd")]
    pub(crate) entities: HashMap<String, Entity>,
}

/// One picture Wikidata lists as an entity's logo.
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct LogoClaim {
    /// `preferred`, `normal` or `deprecated`.
    #[serde(deserialize_with = "nd")]
    pub rank: String,
    #[serde(deserialize_with = "nd")]
    mainsnak: MainSnak,
    /// A language's value is an object, others' are strings.
    #[serde(deserialize_with = "nd")]
    qualifiers: HashMap<String, Vec<DataValue>>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct MainSnak {
    #[serde(deserialize_with = "nd")]
    datavalue: ValueBox,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct DataValue {
    #[serde(deserialize_with = "nd")]
    datavalue: ValueBox,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct ValueBox {
    value: Value,
}

impl LogoClaim {
    /// A claim for a file, as Wikidata would have sent it. Only tests need one.
    #[cfg(test)]
    pub(crate) fn of(rank: &str, file: &str, language: &str) -> LogoClaim {
        let mut v = serde_json::json!({"rank": rank, "mainsnak": {"datavalue": {"value": file}}});
        if !language.is_empty() {
            v["qualifiers"] = serde_json::json!({"P407": [{"datavalue": {"value": {"id": language}}}]});
        }
        serde_json::from_value(v).expect("a claim")
    }
}

/// Chooses among an entity's logos. One marked as preferred comes first of all. Otherwise one in
/// English, or in no language in particular, comes before one marked as being in another
/// language: the NES lists its Japanese counterpart's logo as well, and lists it last. Among
/// equals the last is taken, as the newest is usually last.
pub fn best_logo_file(claims: &[LogoClaim]) -> String {
    let (mut best, mut best_score) = (String::new(), -1);
    for c in claims {
        let Value::String(f) = &c.mainsnak.datavalue.value else { continue };
        if f.is_empty() {
            continue;
        }
        let mut score = 1; // no language given
        if let Some(langs) = c.qualifiers.get(WD_LANGUAGE).filter(|l| !l.is_empty()) {
            score = 0;
            for l in langs {
                if l.datavalue.value.get("id").and_then(Value::as_str) == Some(WD_ENGLISH) {
                    score = 2;
                }
            }
        }
        if c.rank == "preferred" {
            score = 3;
        }
        if c.rank != "deprecated" && score >= best_score {
            best = f.clone();
            best_score = score;
        }
    }
    best
}

pub(crate) fn normal_file_title(t: &str) -> String {
    t.replace('_', " ")
}

pub(crate) fn contains_any(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| s.contains(w))
}

/// `s` if it's a web address, or "".
fn web_url(s: &str) -> String {
    let s = s.trim();
    let l = s.to_lowercase();
    if l.starts_with("https://") || l.starts_with("http://") { s.to_string() } else { String::new() }
}

/// Cuts `s` to at most `n` characters.
fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

lazy_re!(HTML_TAGS_RE, r"<[^>]*>");
lazy_re!(
    LOGO_SHORTER_RE,
    r"(?i)(?-u:\s)+(pictures|films?|studios?|entertainment|productions?|animation|television|tv|media|group|company)$"
);

/// Public domain, or a licence that allows reuse, changes (these files are recoloured) and
/// commercial use. "No derivatives" and "non-commercial" never appear on Commons, and aren't taken
/// if one ever does.
pub fn free_logo_license(license: &str) -> bool {
    let l = license.to_lowercase();
    if ["-nc", " nc", "-nd", " nd", "non-free", "fair use"].iter().any(|b| l.contains(b)) {
        return false;
    }
    ["public domain", "pd", "cc0", "cc by", "cc-by", "attribution", "mit", "fal"].iter().any(|p| l.starts_with(p))
}

/// An address the logo chooser may ask the server to show.
pub fn is_logo_preview(raw: &str) -> bool {
    wikimedia_host(raw)
}

pub(crate) fn wikimedia_host(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false };
    if u.scheme() != "https" {
        return false;
    }
    let h = u.host_str().unwrap_or("").to_lowercase();
    h == "wikimedia.org" || h.ends_with(".wikimedia.org")
}

impl WikimediaLogos {
    /// A source that asks Wikidata and Commons through `http`.
    pub fn new(http: Arc<dyn Http>) -> WikimediaLogos {
        WikimediaLogos { http, wikidata_api: WIKIDATA_API.into(), commons_api: COMMONS_API.into() }
    }

    /// Changes the two API addresses. Only tests do.
    pub fn with_apis(mut self, wikidata: &str, commons: &str) -> WikimediaLogos {
        self.wikidata_api = wikidata.into();
        self.commons_api = commons.into();
        self
    }

    pub(crate) fn get<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, base: &str, q: &[(&str, &str)]) -> Result<T, LogoError> {
        let wait = {
            let mut g = WIKI_NEXT.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let wait = g.map(|n| n.saturating_duration_since(now)).unwrap_or_default();
            *g = Some(now + wait + Duration::from_millis(200));
            wait
        };
        if !wait.is_zero() {
            ctx.sleep(wait).map_err(|e| LogoError::Other(e.to_string()))?;
        }
        let mut pairs = q.to_vec();
        pairs.push(("format", "json"));
        let mut req = Request::get(format!("{base}?{}", encode_query(&pairs)));
        req.set_header("User-Agent", USER_AGENT);
        let res = self.http.send(ctx, &req, MAX_ANSWER).map_err(LogoError::Other)?;
        if res.status != 200 {
            return Err(LogoError::Other(format!("wikimedia: {}", res.status_line())));
        }
        decode(&res.body).map_err(|e| LogoError::Other(e.to_string()))
    }

    fn find_named(&self, ctx: &Ctx, kind: &str, name: &str) -> Result<Vec<LogoCandidate>, LogoError> {
        let search: Search = self.get(
            ctx,
            &self.wikidata_api,
            &[("action", "wbsearchentities"), ("search", name), ("language", "en"), ("type", "item"), ("limit", "12")],
        )?;
        if search.search.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = search.search.into_iter().map(|r| r.id).collect();
        let joined = ids.join("|");
        let ents: Entities = self.get(
            ctx,
            &self.wikidata_api,
            &[("action", "wbgetentities"), ("ids", &joined), ("props", "labels|aliases|descriptions|claims"), ("languages", "en")],
        )?;
        let key = brand_key(name);
        struct Pick {
            label: String,
            desc: String,
            file: String,
            exact: bool,
        }
        let mut picks: Vec<Pick> = Vec::new();
        for id in &ids {
            let Some(e) = ents.entities.get(id) else { continue };
            let en_desc = e.descriptions.get("en").map(|v| v.value.clone()).unwrap_or_default();
            let desc = en_desc.to_lowercase();
            if contains_any(&desc, LOGO_NOT_WORDS) || (!desc.is_empty() && !contains_any(&desc, logo_kind_words(kind))) {
                continue;
            }
            let mut file = e.claims.get(WD_LOGO_IMAGE).map(|c| best_logo_file(c)).unwrap_or_default();
            if file.is_empty() {
                file = e.claims.get(WD_ICON).map(|c| best_logo_file(c)).unwrap_or_default();
            }
            if file.is_empty() {
                continue;
            }
            let label = e.labels.get("en").map(|v| v.value.clone()).unwrap_or_default();
            let mut exact = brand_key(&label) == key;
            for a in e.aliases.get("en").into_iter().flatten() {
                exact = exact || brand_key(&a.value) == key;
            }
            picks.push(Pick { label, desc: en_desc, file, exact });
        }
        if picks.is_empty() {
            return Ok(Vec::new());
        }
        let files: Vec<String> = picks.iter().map(|p| format!("File:{}", p.file)).collect();
        let info = self.file_info(ctx, &files)?;
        let mut out: Vec<LogoCandidate> = Vec::new();
        for p in picks {
            let Some(fi) = info.get(&normal_file_title(&format!("File:{}", p.file))) else { continue };
            let mut fi = fi.clone();
            fi.name = p.label;
            fi.note = p.desc;
            fi.exact = p.exact;
            out.push(fi);
        }
        // Exact names first, in the order Wikidata ranked them.
        let mut first: Vec<LogoCandidate> = out.iter().filter(|c| c.exact).cloned().collect();
        first.extend(out.into_iter().filter(|c| !c.exact));
        Ok(first)
    }

    /// Reads Commons' facts about files. Anything whose licence isn't plainly one that allows this
    /// use is left out.
    pub(crate) fn file_info(&self, ctx: &Ctx, titles: &[String]) -> Result<HashMap<String, LogoCandidate>, LogoError> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Meta {
            #[serde(deserialize_with = "nd")]
            value: Value,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Info {
            #[serde(deserialize_with = "nd")]
            thumburl: String,
            #[serde(deserialize_with = "nd")]
            descriptionurl: String,
            #[serde(deserialize_with = "nd")]
            extmetadata: HashMap<String, Meta>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Page {
            #[serde(deserialize_with = "nd")]
            title: String,
            #[serde(deserialize_with = "nd")]
            imageinfo: Vec<Info>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Query {
            #[serde(deserialize_with = "nd")]
            pages: HashMap<String, Page>,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Res {
            #[serde(deserialize_with = "nd")]
            query: Query,
        }
        let joined = titles.join("|");
        let res: Res = self.get(
            ctx,
            &self.commons_api,
            &[
                ("action", "query"),
                ("titles", &joined),
                ("prop", "imageinfo"),
                ("iiprop", "url|mime|extmetadata"),
                ("iiurlwidth", "640"),
                ("iiextmetadatafilter", "LicenseShortName|LicenseUrl|Artist|NonFree|Copyrighted"),
            ],
        )?;
        let mut out = HashMap::new();
        for p in res.query.pages.values() {
            let Some(ii) = p.imageinfo.first() else { continue };
            let meta = |k: &str| -> String { ii.extmetadata.get(k).and_then(|m| m.value.as_str()).unwrap_or("").trim().to_string() };
            let license = meta("LicenseShortName");
            if meta("NonFree").eq_ignore_ascii_case("true") || !free_logo_license(&license) || !wikimedia_host(&ii.thumburl) {
                continue;
            }
            let artist = HTML_TAGS_RE.replace_all(&meta("Artist"), "").trim().to_string();
            out.insert(
                normal_file_title(&p.title),
                LogoCandidate {
                    source: "wikimedia".into(),
                    source_id: p.title.strip_prefix("File:").unwrap_or(&p.title).to_string(),
                    image_url: ii.thumburl.clone(),
                    page_url: web_url(&ii.descriptionurl),
                    license,
                    license_url: web_url(&meta("LicenseUrl")),
                    credit: clip(&artist, 300),
                    ..Default::default()
                },
            );
        }
        Ok(out)
    }
}

impl LogoSource for WikimediaLogos {
    /// Lists candidates, best first. `exact` marks those whose name is the name asked about, which
    /// are the only ones used without someone choosing.
    fn find(&self, ctx: &Ctx, kind: &str, name: &str) -> Result<Vec<LogoCandidate>, LogoError> {
        let out = self.find_named(ctx, kind, name)?;
        if out.is_empty() {
            let short = LOGO_SHORTER_RE.replace(name, "").into_owned();
            if short != name && !short.is_empty() {
                return self.find_named(ctx, kind, &short);
            }
        }
        Ok(out)
    }

    /// Downloads a candidate's picture.
    fn fetch(&self, ctx: &Ctx, c: &LogoCandidate) -> Result<Vec<u8>, LogoError> {
        if !wikimedia_host(&c.image_url) {
            return Err(LogoError::Other("not a Wikimedia address".into()));
        }
        let mut req = Request::get(c.image_url.clone());
        req.set_header("User-Agent", USER_AGENT);
        let res = self.http.send(ctx, &req, MAX_LOGO_BYTES + 1).map_err(LogoError::Other)?;
        if res.status != 200 {
            return Err(LogoError::Other(format!("wikimedia: {}", res.status_line())));
        }
        Ok(res.body)
    }
}
