//! Asking one service for things: spacing requests out, scrubbing secrets from errors, reading
//! bounded answers, and making what a source says safe to show.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::de::DeserializeOwned;

use crate::ctx::Ctx;
use crate::error::{Error, RateLimited, Result};
use crate::http::{Http, Request, Response};
use crate::lazy::lazy_re;

/// Says who is asking, as Wikimedia and others require.
pub const USER_AGENT: &str = "WittyPlay (https://github.com/wittywilla/WittyPlay)";

/// Caps what is read from one answer. Lists of a whole console's games from Wikidata are the
/// largest thing anyone sends.
pub const MAX_ANSWER: usize = 32 << 20;

struct GateState {
    next: Instant,
    until: Option<SystemTime>,
    why: String,
}

/// Spaces out requests to one service.
pub struct Gate {
    gap: std::sync::atomic::AtomicU64,
    state: Mutex<GateState>,
}

impl Gate {
    /// A gate that leaves `gap` between requests.
    pub fn new(gap: Duration) -> Gate {
        Gate {
            gap: std::sync::atomic::AtomicU64::new(gap.as_nanos() as u64),
            state: Mutex::new(GateState { next: Instant::now(), until: None, why: String::new() }),
        }
    }

    /// Waits for this request's turn. A service that asked us to stop gets `RateLimited` at once.
    pub fn wait(&self, ctx: &Ctx) -> Result<()> {
        let wait;
        {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(until) = g.until
                && SystemTime::now() < until
            {
                return Err(Error::RateLimited(RateLimited { until, why: g.why.clone() }));
            }
            let now = Instant::now();
            wait = g.next.saturating_duration_since(now);
            g.next = now + wait + Duration::from_nanos(self.gap.load(std::sync::atomic::Ordering::Relaxed));
        }
        if wait.is_zero() {
            return match ctx.err() {
                Some(e) => Err(e),
                None => Ok(()),
            };
        }
        ctx.sleep(wait)
    }

    /// Changes the time left between requests.
    pub fn set_gap(&self, gap: Duration) {
        self.gap.store(gap.as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
    }

    /// Adds to the wait before the next request.
    pub fn delay(&self, d: Duration) {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        g.next += d;
    }

    /// Stops asking for `d`, and says so.
    pub fn pause(&self, d: Duration, why: &str) -> RateLimited {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let until = SystemTime::now() + d;
        if g.until.is_none_or(|u| until > u) {
            g.until = Some(until);
            g.why = why.to_string();
        }
        RateLimited { until: g.until.unwrap_or(until), why: g.why.clone() }
    }
}

/// How a client counts the requests it spends against an allowance.
pub type Meter = Arc<dyn Fn(i64) -> Result<()> + Send + Sync>;

/// Asks one service for things, and never lets an address carrying a key reach an error message
/// or a log.
pub struct Client {
    http: Arc<dyn Http>,
    secrets: Mutex<Vec<String>>,
    gate: Gate,
    name: String,
    meter: Mutex<Option<Meter>>,
}

impl Client {
    /// Makes a client that leaves `gap` between requests.
    pub fn new(name: &str, http: Arc<dyn Http>, gap: Duration) -> Client {
        Client { http, secrets: Mutex::new(Vec::new()), gate: Gate::new(gap), name: name.to_string(), meter: Mutex::new(None) }
    }

    /// Sets what is scrubbed from every error this client returns.
    pub fn set_secrets(&self, secrets: Vec<String>) {
        *self.secrets.lock().unwrap_or_else(|e| e.into_inner()) = secrets;
    }

    /// Gives the client a way to count what it spends.
    pub fn set_meter(&self, m: Option<Meter>) {
        *self.meter.lock().unwrap_or_else(|e| e.into_inner()) = m;
    }

    /// The service's name, as errors say it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The gate that spaces this client's requests.
    pub fn gate(&self) -> &Gate {
        &self.gate
    }

    /// Takes secrets out of a message.
    pub fn scrub_text(&self, msg: &str) -> String {
        let mut msg = msg.to_string();
        for s in self.secrets.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            if !s.is_empty() && msg.contains(s.as_str()) {
                msg = msg.replace(s.as_str(), "***");
            }
        }
        msg
    }

    /// Takes secrets out of an error.
    pub fn scrub(&self, e: Error) -> Error {
        match e {
            Error::Other(s) => Error::Other(self.scrub_text(&s)),
            e => e,
        }
    }

    /// Sends a request, spacing it out from the last. A request that succeeds in being answered
    /// counts toward the service's allowance. The body is cut at `limit` bytes.
    pub fn do_request(&self, ctx: &Ctx, req: &mut Request, limit: usize) -> Result<Response> {
        self.gate.wait(ctx)?;
        let meter = self.meter.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(m) = meter {
            m(1)?;
        }
        if req.header("User-Agent").is_empty() {
            req.set_header("User-Agent", USER_AGENT);
        }
        match self.http.send(ctx, req, limit) {
            Ok(r) => Ok(r),
            Err(_) => Err(match ctx.err() {
                Some(e) => e,
                None => Error::Other(format!("{} did not answer", self.name)),
            }),
        }
    }

    /// Turns a status that isn't success into the error that means.
    pub fn status_error(&self, res: &Response) -> Error {
        match res.status {
            401 | 403 => Error::Key,
            404 => Error::NotFound,
            429 | 420 | 430 => {
                let mut d = Duration::from_secs(60);
                if let Ok(s) = res.header("Retry-After").trim().parse::<i64>()
                    && s > 0
                {
                    d = Duration::from_secs(s.min(86400) as u64);
                }
                Error::RateLimited(self.gate.pause(d, &res.status_line()))
            }
            _ => Error::Other(format!("{} answered {}", self.name, res.status_line())),
        }
    }

    /// Sends a request and returns the body of a successful answer (at most `limit` bytes).
    pub fn read(&self, ctx: &Ctx, req: &mut Request, limit: usize) -> Result<Vec<u8>> {
        let res = self.do_request(ctx, req, limit)?;
        if res.status != 200 {
            return Err(self.status_error(&res));
        }
        Ok(res.body)
    }

    /// Sends a request and decodes the answer as JSON.
    pub fn json<T: DeserializeOwned>(&self, ctx: &Ctx, req: &mut Request) -> Result<T> {
        req.set_header("Accept", "application/json");
        let res = self.do_request(ctx, req, MAX_ANSWER)?;
        if res.status != 200 {
            return Err(self.status_error(&res));
        }
        decode(&res.body).map_err(|_| Error::Other(self.scrub_text(&format!("{} sent something that isn't JSON", self.name))))
    }

    /// `json` for a plain address.
    pub fn get<T: DeserializeOwned>(&self, ctx: &Ctx, url: &str) -> Result<T> {
        self.json(ctx, &mut Request::get(url))
    }
}

/// Decodes the first JSON value in a body and ignores what follows it, as Go's decoder did.
pub fn decode<T: DeserializeOwned>(b: &[u8]) -> std::result::Result<T, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(b);
    T::deserialize(&mut de)
}

/// Makes a JSON `null` count as the type's default, as Go's decoder let it.
pub fn null_default<'de, D, T>(d: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(<Option<T> as serde::Deserialize>::deserialize(d)?.unwrap_or_default())
}

lazy_re!(HTML_TAG_RE, r"(?s)<[^>]*>");
lazy_re!(BLOCK_RE, r"(?i)<\s*(?:br|/p|/div|/li|/h[1-6])[^>]*>");
lazy_re!(BLANK_RE, r"[ \t]+");
lazy_re!(BREAKS_RE, r"\n{3,}");

/// The most a long text keeps.
pub const MAX_TEXT: usize = 8000;

/// Says whether a character is in Unicode's Format (Cf) category.
fn is_format(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 | 0x180E
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF
        | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// Makes something a source sent safe and tidy to show: plain words with no markup or control
/// characters, and not too much of them. A page escapes it again; this keeps stray tags from
/// showing up as text, and keeps pages a sensible size.
pub fn text(s: &str) -> String {
    let s = BLOCK_RE.replace_all(s, "\n");
    let s = HTML_TAG_RE.replace_all(&s, "");
    let s = htmlize::unescape(s.as_ref());
    let s: String = s
        .chars()
        .filter_map(|r| {
            if r == '\n' {
                Some(r)
            } else if r == '\t' {
                Some(' ')
            } else if r.is_control() || is_format(r) {
                None
            } else {
                Some(r)
            }
        })
        .collect();
    let s = BLANK_RE.replace_all(&s, " ");
    let s = BREAKS_RE.replace_all(&s, "\n\n");
    let s = s.trim();
    if s.chars().count() > MAX_TEXT {
        let cut: String = s.chars().take(MAX_TEXT).collect();
        return format!("{}…", cut.trim());
    }
    s.to_string()
}

/// `text` for a single short field, such as a publisher's name.
pub fn line(s: &str) -> String {
    let t = text(s);
    let s = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 200 {
        return s.chars().take(200).collect();
    }
    s
}

/// Cleans a list of short fields, dropping empties and repeats.
pub fn lines<S: AsRef<str>>(input: &[S], most: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for s in input {
        let s = line(s.as_ref());
        let k = s.to_lowercase();
        if !s.is_empty() && seen.insert(k) {
            out.push(s);
            if out.len() >= most {
                break;
            }
        }
    }
    out
}

/// Keeps an address only if it's a plain web one with no login in it.
pub fn web_address(s: &str) -> String {
    let s = s.trim();
    let Ok(u) = url::Url::parse(s) else { return String::new() };
    if (u.scheme() != "https" && u.scheme() != "http")
        || u.host_str().is_none_or(|h| h.is_empty())
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return String::new();
    }
    if s.contains(char::is_whitespace) || s.contains('#') { u.to_string() } else { s.to_string() }
}

/// A date from seconds since 1970, as YYYY-MM-DD, or "".
pub fn unix_date(sec: i64) -> String {
    if sec <= 0 {
        return String::new();
    }
    match time::OffsetDateTime::from_unix_timestamp(sec) {
        Ok(t) => format!("{:04}-{:02}-{:02}", t.year(), u8::from(t.month()), t.day()),
        Err(_) => String::new(),
    }
}

/// Keeps a date only in a form we understand: YYYY, YYYY-MM or YYYY-MM-DD.
pub fn clean_date(s: &str) -> String {
    let mut s = s.trim();
    if s.len() > 10 {
        // Cut at a character boundary at or before byte 10, as Go cut the bytes.
        let mut n = 10;
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        s = &s[..n];
    }
    if crate::names::first_year(s) == 0 {
        return String::new();
    }
    for (i, c) in s.char_indices() {
        if (i == 4 || i == 7) && c != '-' {
            return s[..4].to_string();
        }
        if i != 4 && i != 7 && !c.is_ascii_digit() {
            return s[..4].to_string();
        }
    }
    // Only whole parts that can be: "2001-1" or "2001-13" is the year, "2001-02-3" or
    // "2001-02-40" the month. Two dates are compared as text, so a part left half-way would sort
    // wrongly as well as read wrongly.
    if s.len() < 7 || !in_range(&s[5..7], 1, 12) {
        return s[..4].to_string();
    }
    if s.len() < 10 || !in_range(&s[8..10], 1, 31) {
        return s[..7].to_string();
    }
    s.to_string()
}

/// Two digits, from `lo` to `hi`.
fn in_range(d: &str, lo: i32, hi: i32) -> bool {
    let b = d.as_bytes();
    let n = (b[0] as i32 - 48) * 10 + (b[1] as i32 - 48);
    n >= lo && n <= hi
}

const PATH_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~')
    .remove(b'$')
    .remove(b'&')
    .remove(b'+')
    .remove(b'=')
    .remove(b':')
    .remove(b'@');

const QUERY_COMPONENT: &percent_encoding::AsciiSet =
    &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// Escapes a string for use as one segment of a path, as Go's `url.PathEscape` does.
pub fn path_escape(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, PATH_SEGMENT).to_string()
}

/// Escapes a string for use in a query, as Go's `url.QueryEscape` does (a space is `+`).
pub fn query_escape(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, QUERY_COMPONENT).to_string().replace("%20", "+")
}

/// Builds a query string from pairs, sorted by key as Go's `url.Values.Encode` does.
pub fn encode_query(pairs: &[(&str, &str)]) -> String {
    let mut v: Vec<(&str, &str)> = pairs.to_vec();
    v.sort_by(|a, b| a.0.cmp(b.0));
    v.iter().map(|(k, val)| format!("{}={}", query_escape(k), query_escape(val))).collect::<Vec<_>>().join("&")
}
