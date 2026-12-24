// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where WittyPlay finds out about games: the sources, the owner's order
//! for them, the keys they need (the server's secrets for WittyPlay, read with `get_secret` and
//! never logged or sent anywhere but to the source they're for), and how many requests a source
//! with an allowance has spent.

use crate::app::App;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use witty::host::HostClient;
use wittyplay_meta::client::Meter;
use wittyplay_meta::libretro::{Libretro, LibretroArt};
use wittyplay_meta::types::{About, Source};
use wittyplay_meta::{Ctx, Error as MetaError};

/// The secrets the sources use, by the name the server keeps them under.
pub const GAME_SOURCE_KEYS: [&str; 9] =
    ["igdbClientId", "igdbClientSecret", "rawgKey", "tgdbKey", "ssUser", "ssPassword", "ssDevId", "ssDevPassword", "retroAchievementsKey"];

/// The keys whose change doesn't send games to be asked again: they are for the achievements.
pub const ACHIEVEMENT_KEYS: [&str; 1] = ["retroAchievementsKey"];

/// The order sources are believed in, until the owner changes it.
pub const DEFAULT_SOURCE_ORDER: [&str; 8] =
    ["igdb", "screenscraper", "libretro", "libretroart", "wikidata", "rawg", "tgdb", "retroachievements"];

/// The setting that holds the owner's list of sources.
pub const CFG_GAME_SOURCES: &str = "gameSources";
/// Whether Wikidata may be asked (on by default).
pub const CFG_WIKIDATA: &str = "wikidata";

/// One source in the owner's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSetting {
    /// Its id.
    pub id: String,
    /// Switched on.
    #[serde(default)]
    pub on: bool,
}

/// The owner's list completed: unknown ids dropped, repeats dropped, and every source missing from
/// it added in the default order, switched on (Wikidata only when it may be asked).
pub fn source_order(saved: &[SourceSetting], wikidata: bool) -> Vec<SourceSetting> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for s in saved {
        if DEFAULT_SOURCE_ORDER.contains(&s.id.as_str()) && seen.insert(s.id.clone()) {
            out.push(s.clone());
        }
    }
    for id in DEFAULT_SOURCE_ORDER {
        if !seen.contains(id) {
            out.push(SourceSetting { id: id.to_string(), on: id != "wikidata" || wikidata });
        }
    }
    out
}

/// What the sources are made from, for tests to replace.
pub type Built = (Vec<Arc<dyn Source>>, Option<Arc<LibretroArt>>);
/// Makes the sources from the keys.
pub type Builder = Arc<dyn Fn(&BTreeMap<String, String>) -> Built + Send + Sync>;

/// Everything a source needs has been given.
pub fn source_usable(about: &About, keys: &BTreeMap<String, String>) -> bool {
    if !about.unavailable.is_empty() {
        return false;
    }
    about.fields.iter().all(|f| !keys.get(&f.setting).is_none_or(String::is_empty) || !f.hint.is_empty())
}

/// The sources in use, kept while the settings they're built from stay the same, so their pacing
/// and sign-ins carry over.
pub struct SourceSet {
    /// What it was built from.
    pub signature: String,
    /// Every source by id.
    pub all: BTreeMap<String, Arc<dyn Source>>,
    /// Every source, in the owner's order.
    pub order: Vec<String>,
    /// Those switched on and able to run, in the owner's order.
    pub on: Vec<String>,
    /// The thumbnails list, for decorating a search.
    pub art: Option<Arc<LibretroArt>>,
}

impl SourceSet {
    /// Whether a source is switched on and able to run.
    pub fn is_on(&self, id: &str) -> bool {
        self.on.iter().any(|o| o == id)
    }
}

/// Where the sources keep what they learn, in the module's cache folder.
pub fn gamemeta_cache(app: &App) -> std::path::PathBuf {
    app.dir.clone().unwrap_or_default().join("cache").join("gamemeta")
}

/// The production sources: every one WittyPlay knows, over `http`.
pub fn build_sources(app: &App, keys: &BTreeMap<String, String>) -> Built {
    use wittyplay_meta::screenscraper::ScreenScraperConfig;
    let shared: Arc<dyn wittyplay_meta::http::Http> = crate::net::shared();
    // Without its database the module can ask nobody.
    let http = match app.db() {
        Ok(db) => crate::online::asking(db, shared),
        Err(_) => crate::online::nobody(),
    };
    let key = |k: &str| keys.get(k).cloned().unwrap_or_default();
    let cache = gamemeta_cache(app);
    let libretro = Arc::new(Libretro::new(http.clone(), cache.join("libretro")));
    let art = Arc::new(LibretroArt::new(libretro.clone()));
    let list: Vec<Arc<dyn Source>> = vec![
        libretro,
        art.clone(),
        Arc::new(wittyplay_meta::wikidata::WikidataSource::new(http.clone(), cache.join("wikidata"))),
        Arc::new(wittyplay_meta::igdb::Igdb::new(http.clone(), &key("igdbClientId"), &key("igdbClientSecret"))),
        Arc::new(wittyplay_meta::screenscraper::ScreenScraper::new(
            http.clone(),
            ScreenScraperConfig {
                user: key("ssUser"),
                password: key("ssPassword"),
                dev_user: key("ssDevId"),
                dev_pass: key("ssDevPassword"),
                soft_name: String::new(),
            },
        )),
        Arc::new(wittyplay_meta::rawg::Rawg::new(http.clone(), &key("rawgKey"))),
        Arc::new(wittyplay_meta::tgdb::Tgdb::new(http.clone(), &key("tgdbKey"))),
        Arc::new(wittyplay_meta::retroachievements::RetroAchievements::new(
            http,
            &key("retroAchievementsKey"),
            cache.join("retroachievements"),
        )),
    ];
    (list, Some(art))
}

/// Reads the keys from the server. A key the server can't say stays as it was last read.
pub async fn read_keys(host: &HostClient, last: Option<&BTreeMap<String, String>>) -> BTreeMap<String, String> {
    let mut keys = BTreeMap::new();
    for k in GAME_SOURCE_KEYS {
        match host.get_secret(k).await {
            Ok(s) => {
                keys.insert(k.to_string(), s.value.trim().to_string());
            }
            Err(_) => {
                if let Some(v) = last.and_then(|l| l.get(k)) {
                    keys.insert(k.to_string(), v.clone());
                }
            }
        }
    }
    keys
}

/// The owner's list as saved, completed.
pub fn saved_source_order(app: &App) -> Vec<SourceSetting> {
    let saved: Vec<SourceSetting> = app.config(CFG_GAME_SOURCES).ok().flatten().unwrap_or_default();
    source_order(&saved, wikidata_on(app))
}

/// Whether Wikidata may be asked.
pub fn wikidata_on(app: &App) -> bool {
    app.config::<bool>(CFG_WIKIDATA).ok().flatten().unwrap_or(true)
}

/// Takes over the server's "Ask Wikidata" setting.
pub async fn use_wikidata(app: &App, host: &HostClient) {
    let on = app.settings.text(host, CFG_WIKIDATA, "1").await != "0";
    if let Err(e) = app.set_config(CFG_WIKIDATA, Some(&on)) {
        tracing::warn!(cat = "games", err = %e.message, "the Wikidata setting could not be kept");
    }
}

/// Builds the sources the keys and the owner's list ask for.
pub fn build_set(app: &Arc<App>, keys: &BTreeMap<String, String>, builder: Option<&Builder>) -> SourceSet {
    let mut sig = String::new();
    for k in GAME_SOURCE_KEYS {
        sig.push_str(&format!("{k}={}\n", keys.get(k).map_or("", String::as_str)));
    }
    let order = saved_source_order(app);
    for o in &order {
        sig.push_str(&o.id);
        if o.on {
            sig.push('+');
        }
    }
    let (list, art) = match builder {
        Some(b) => b(keys),
        None => build_sources(app, keys),
    };
    let all: BTreeMap<String, Arc<dyn Source>> = list.into_iter().map(|s| (s.about().id, s)).collect();
    let (mut ord, mut on) = (Vec::new(), Vec::new());
    for o in &order {
        let Some(src) = all.get(&o.id) else { continue };
        ord.push(o.id.clone());
        if src.sidecar() {
            continue; // listed, never asked about games
        }
        if o.on && source_usable(&src.about(), keys) {
            on.push(o.id.clone());
        }
    }
    for (id, src) in &all {
        src.set_meter(meter_for(app, id, src.as_ref()));
    }
    SourceSet { signature: sig, all, order: ord, on, art }
}

/// What a source has spent this period, kept in WittyPlay's settings so a restart doesn't forget.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeterState {
    /// Which day or month it counts.
    pub period: String,
    /// Requests spent.
    pub used: i64,
}

/// The day or month a time falls in, as text.
pub fn period_key(period: &str, t: SystemTime) -> String {
    let (y, m, d) = civil(t);
    if period == "day" { format!("{y:04}-{m:02}-{d:02}") } else { format!("{y:04}-{m:02}") }
}

/// When the day or month a time falls in ends.
pub fn period_end(period: &str, t: SystemTime) -> SystemTime {
    let secs = t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let days = secs.div_euclid(86400);
    let end_days = if period == "day" {
        days + 1
    } else {
        let (y, m, _) = civil(t);
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        days_from_civil(ny, nm, 1)
    };
    SystemTime::UNIX_EPOCH + Duration::from_secs((end_days * 86400).max(0) as u64)
}

/// (year, month, day) in UTC.
fn civil(t: SystemTime) -> (i64, i64, i64) {
    let days = t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64).div_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

static METER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Counts the requests a source with an allowance spends.
fn meter_for(app: &Arc<App>, id: &str, src: &dyn Source) -> Option<Meter> {
    let al = src.allowance()?;
    if al.n <= 0 {
        return None;
    }
    let (app, key) = (app.clone(), format!("gameSourceUse.{id}"));
    Some(Arc::new(move |n: i64| {
        let _g = METER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = SystemTime::now();
        let mut st = MeterState { period: period_key(al.period, now), used: 0 };
        if let Ok(Some(saved)) = app.config::<MeterState>(&key)
            && saved.period == st.period
        {
            st.used = saved.used;
        }
        if st.used + n > al.n {
            return Err(MetaError::RateLimited(wittyplay_meta::error::RateLimited {
                until: period_end(al.period, now),
                why: format!("this {}'s allowance is used up", al.period),
            }));
        }
        st.used += n;
        let _ = app.set_config(&key, Some(&st));
        Ok(())
    }))
}

/// One source as the setup wizard, Settings and the apps show it.
#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    #[serde(flatten)]
    /// What it is.
    pub about: About,
    /// Switched on.
    pub on: bool,
    /// It has everything it needs, so being on means it's in use.
    pub ready: bool,
    /// Which of its fields have a value. The values never leave the server.
    pub saved: Vec<String>,
    /// Requests spent this period.
    #[serde(skip_serializing_if = "is_zero")]
    pub used: i64,
    /// How many it may spend.
    #[serde(skip_serializing_if = "is_zero")]
    pub allowance: i64,
    /// `day` or `month`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub period: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// Every source, in the owner's order.
pub fn source_views(app: &App, set: &SourceSet, keys: &BTreeMap<String, String>) -> Vec<SourceView> {
    let on: BTreeMap<String, bool> = saved_source_order(app).into_iter().map(|o| (o.id, o.on)).collect();
    set.order
        .iter()
        .filter_map(|id| set.all.get(id).map(|s| (id, s)))
        .map(|(id, src)| {
            let about = src.about();
            let saved =
                about.fields.iter().filter(|f| keys.get(&f.setting).is_some_and(|v| !v.is_empty())).map(|f| f.setting.clone()).collect();
            let mut v = SourceView {
                ready: source_usable(&about, keys),
                about,
                on: on.get(id).copied().unwrap_or(false),
                saved,
                used: 0,
                allowance: 0,
                period: String::new(),
            };
            if let Some(al) = src.allowance() {
                v.allowance = al.n;
                v.period = al.period.to_string();
                if let Ok(Some(st)) = app.config::<MeterState>(&format!("gameSourceUse.{id}"))
                    && st.period == period_key(al.period, SystemTime::now())
                {
                    v.used = st.used;
                }
            }
            v
        })
        .collect()
}

/// Why a test of a source failed, in words fit to show.
pub enum TestFailure {
    /// No source has that id.
    NoSuchSource,
    /// The words to show.
    Said(String),
}

/// Tries a source with these details, or the saved ones where a detail is left out, without saving
/// anything. The answer is safe to show.
pub fn test_source(
    app: &Arc<App>,
    saved: &BTreeMap<String, String>,
    builder: Option<&Builder>,
    id: &str,
    fields: &BTreeMap<String, String>,
) -> Result<String, TestFailure> {
    let mut keys = saved.clone();
    for (k, v) in fields {
        if GAME_SOURCE_KEYS.contains(&k.as_str()) && !v.trim().is_empty() && !v.contains('•') {
            keys.insert(k.clone(), v.trim().to_string());
        }
    }
    let src = {
        let (list, _) = match builder {
            Some(b) => b(&keys),
            None => build_sources(app, &keys),
        };
        list.into_iter().find(|s| s.about().id == id)
    };
    let Some(src) = src else { return Err(TestFailure::NoSuchSource) };
    for f in &src.about().fields {
        if keys.get(&f.setting).is_none_or(String::is_empty) && f.hint.is_empty() {
            return Err(TestFailure::Said(format!("Fill in {} first.", f.label)));
        }
    }
    let ctx = Ctx::background().with_timeout(Duration::from_secs(20));
    match src.test(&ctx) {
        Ok(m) => Ok(m),
        Err(MetaError::Key) => Err(TestFailure::Said("The service didn't accept these details. Check that you copied all of them.".into())),
        Err(MetaError::NotSet) => Err(TestFailure::Said("This source needs more details before it can be tried.".into())),
        Err(MetaError::DeadlineExceeded) => Err(TestFailure::Said("No answer from the service. Is this server online?".into())),
        Err(e) => Err(TestFailure::Said(e.to_string())),
    }
}
