// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Finding out about games, in the background. A scan only lists
//! files and asks WittyPlay to describe the new ones, which answers with what it knows at once and
//! queues the rest here.
//!
//! The worker is one thread, asleep until it is kicked or until the earliest time something is due
//! (a retry, a picture to try again, a prune). It works through `wittyplay_game_details` a batch at
//! a time. Each game's question goes to each source once and the answer is kept, so a restart loses
//! nothing, changing the order of sources costs no requests, and adding a source only asks that
//! one. Sources pace themselves, and one that says stop is left alone until it says it can be asked
//! again. Pictures come last, in their own pass, because they're the slow part. What's found is set
//! on the server's item through the host API.
//!
//! The sources are synchronous; the host is not. The thread asks the host through the runtime's
//! handle, so nothing here runs on the server's request threads.

use crate::app::App;
use crate::details::{DONE, GameRow, PENDING, TEST_CONSOLE, image_name, list_of, pending_where};
use crate::gameitem::{Game, clip_text, path_base};
use crate::meta_sources::{ACHIEVEMENT_KEYS, Builder, GAME_SOURCE_KEYS, SourceSet, build_set, read_keys, saved_source_order};
use crate::tasks::Task;
use crate::web::Fail;
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use tokio_util::sync::CancellationToken;
use witty::{
    Problem,
    host::{HostClient, ItemPatch, RatingValue},
};
use wittyplay_archive::in_library;
use wittyplay_meta::http::{Http, Request};
use wittyplay_meta::merge::{ACCEPT_CONFIDENCE, Answer, Credit, merge};
use wittyplay_meta::names::{clean_name, drop_disc_tag, search_title, serial_in_name, year as year_of};
use wittyplay_meta::retroachievements::RetroAchievements;
use wittyplay_meta::types::{Candidate, Info, METHOD_MANUAL, Query};
use wittyplay_meta::{Ctx, Error as MetaError};

/// How many games are worked on at once. Bulk sources get a batch's worth of questions in one go.
pub const BATCH: usize = 50;

/// How far apart pictures from one site are asked for.
const PICTURE_GAP: Duration = Duration::from_millis(250);

/// Pictures larger than this are not kept.
const MAX_PICTURE: usize = 20 << 20;

/// How long after the last of a run of events that may have taken games away the server is asked
/// which are gone: a scan sends many.
const PRUNE_AFTER: Duration = Duration::from_secs(30);

/// What the worker keeps between rounds.
#[derive(Default)]
struct State {
    kicked: bool,
    stop: bool,
    started: bool,
    running: bool,
    phase: String,
    keys: Option<BTreeMap<String, String>>,
    set: Option<Arc<SourceSet>>,
    paused: BTreeMap<String, (SystemTime, String)>,
    gates: BTreeMap<String, Instant>,
    prune_at: Option<Instant>,
    /// The round of work going on, as its row in the server's Tasks shows it.
    round: Option<Arc<Round>>,
    /// An administrator cancelled the last round: what still waits stays until something new comes.
    held: bool,
    /// The achievements source, for the key it was made with.
    achievements: Option<(String, Arc<RetroAchievements>)>,
}

/// One round of work, from finding something to do to having done it all.
struct Round {
    task: Task,
    stop: CancellationToken,
    /// Of this phase: its words, how many games are done, and of how many.
    at: Mutex<(&'static str, usize, usize)>,
}

/// The three parts of a round, in order: what WittyPlay can say by itself, what the sources say,
/// and their pictures.
#[derive(Clone, Copy)]
enum Phase {
    Identify,
    Details,
    Pictures,
}

impl Phase {
    /// The word `status` answers with.
    fn id(self) -> &'static str {
        match self {
            Phase::Identify => "identify",
            Phase::Details => "details",
            Phase::Pictures => "pictures",
        }
    }

    /// What the row in Tasks says.
    fn words(self) -> &'static str {
        match self {
            Phase::Identify => "Identifying games",
            Phase::Details => "Finding details",
            Phase::Pictures => "Fetching pictures",
        }
    }

    /// Which games wait for it now.
    fn waiting(self) -> String {
        match self {
            Phase::Identify => unasked_locally(),
            Phase::Details => format!("{} AND next_try <= {}", pending_where(), unix_now()),
            Phase::Pictures => format!("art_wanted = 1 AND art_next <= {}", unix_now()),
        }
    }
}

/// Games the list of known games on this server hasn't been asked about.
fn unasked_locally() -> String {
    format!(
        "{} AND NOT EXISTS (SELECT 1 FROM wittyplay_game_answers s WHERE s.item_id = d.item_id AND s.source = 'libretro')",
        pending_where()
    )
}

/// Runs the background work for one `App`.
pub struct Worker {
    app: Arc<App>,
    host: HostClient,
    rt: tokio::runtime::Handle,
    http: Arc<dyn Http>,
    builder: Option<Builder>,
    state: Mutex<State>,
    cv: Condvar,
    /// One reading of the keys at a time: the worker and a page asking at once would each compare
    /// with a stale last reading and each ask games again.
    reading: Mutex<()>,
}

/// Pictures on offer as (source's name, reference), and the names of the sources that couldn't answer.
pub type ArtOffers = (Vec<(String, String)>, Vec<String>);

/// Why a picture could not be kept.
#[derive(Debug)]
pub enum PictureError {
    /// It doesn't exist, so try another.
    None,
    /// Worth trying again later.
    Later(String),
}

impl App {
    /// The worker, once the module has started.
    pub fn worker(&self) -> Option<Arc<Worker>> {
        self.worker_slot().get().cloned()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The status a source's error is answered with.
pub fn source_status(e: &MetaError) -> u16 {
    match e {
        MetaError::NotFound => 404,
        MetaError::Key | MetaError::NotSet => 409,
        _ => 502,
    }
}

/// And the words.
pub fn source_message(e: &MetaError) -> String {
    match e {
        MetaError::NotFound => "That source doesn't know this game.".into(),
        MetaError::Key => "The source didn't accept its key. Check it in WittyPlay's settings, Game details.".into(),
        MetaError::NotSet => "That source needs a key. Add one in WittyPlay's settings, Game details.".into(),
        e => e.to_string(),
    }
}

/// The order questions are asked in, which isn't the order answers are trusted in: free, local
/// answers first, so the rest can be asked by the exact name the file turned out to have.
pub fn fetch_order(ids: &[String]) -> Vec<String> {
    let rank = |id: &str| match id {
        "libretro" | "libretroart" => 0,
        "wikidata" => 1,
        "screenscraper" => 2,
        _ => 3,
    };
    let mut out = ids.to_vec();
    out.sort_by_key(|i| rank(i));
    out
}

/// How long to wait before asking again after `tries` failures.
pub fn backoff(tries: i64) -> Duration {
    let t = tries.clamp(0, 8) as u32;
    Duration::from_secs(300u64 << t).min(Duration::from_secs(24 * 3600))
}

/// A game's file name without its extension. For an archive that's everything that makes it one,
/// and the game's own extension if the name carries it too.
pub fn game_base_name(name: &str) -> String {
    let strip = |s: &str| match s.rfind('.') {
        Some(i) if i > 0 => s[..i].to_string(),
        _ => s.to_string(),
    };
    if !wittyplay_archive::is_archive(name) {
        return strip(name);
    }
    let base = wittyplay_archive::base_name(name);
    match base.rfind('.') {
        Some(i) if i > 0 && wittyplay_core::consoles::known_extension(&base[i..].to_lowercase()) => base[..i].to_string(),
        _ => base,
    }
}

/// What a game is called going by its file alone: the title the scan gave it, and the tags its
/// file's name has.
pub fn game_title_of(r: &GameRow) -> (String, String) {
    let mut stem = game_base_name(path_base(&r.path));
    if !r.entry_name.is_empty() {
        stem = r.entry_name.clone();
    }
    let (mut title, tags) = clean_name(&stem);
    if !r.title.is_empty() {
        title = r.title.clone();
    }
    (title, tags)
}

fn game_clean_title(name: &str) -> String {
    clean_name(name).0
}

/// What a game is asked about.
#[derive(Debug, Clone)]
pub struct Job {
    /// Its row.
    pub meta: GameRow,
    /// What to ask.
    pub lookup: Query,
}

/// Answers in the owner's order, for the ones that said something.
pub fn answers_in_order(answers: &BTreeMap<String, Info>, order: &[String]) -> Vec<Answer> {
    order.iter().filter_map(|id| answers.get(id).map(|i| Answer { source: id.clone(), info: Some(i.clone()) })).collect()
}

/// What to set on the server's item, and what to take away.
#[derive(Debug, Default, Clone)]
pub struct Fields {
    /// The title.
    pub title: Option<String>,
    /// The year.
    pub year: Option<i64>,
    /// Fields, under their short names; a null takes one away.
    pub set: BTreeMap<String, Value>,
    /// The youngest age it is for, given to the server by [`give_age`].
    pub age: Option<i32>,
}

/// Gives a game's age to the server, which then holds everyone's age limit to it. On its own, because one an
/// administrator chose stays (409), and that mustn't keep the game's other fields from being set.
pub async fn give_age(host: &HostClient, item: &str, age: i32) -> Result<(), Problem> {
    let rating = Some(RatingValue { system: "age".into(), value: age.max(0).to_string() });
    match host.update_item(item, &ItemPatch { rating, ..Default::default() }).await {
        Ok(_) => Ok(()),
        Err(p) if matches!(p.status, 404 | 409) => Ok(()),
        Err(p) if p.status == 403 => {
            tracing::warn!(
                cat = "games",
                item,
                code = p.code,
                "the server doesn't take this game's age rating, so age limits don't hold for it"
            );
            Ok(())
        }
        Err(p) => Err(p),
    }
}

impl Fields {
    fn clear(&mut self, name: &str) {
        self.set.insert(name.to_string(), Value::Null);
    }

    fn put(&mut self, name: &str, v: Value) {
        self.set.insert(name.to_string(), v);
    }

    fn is_empty(&self) -> bool {
        self.title.is_none() && self.year.is_none() && self.set.is_empty()
    }

    fn patch(&self) -> ItemPatch {
        ItemPatch {
            title: self.title.clone(),
            year: self.year,
            fields: self.set.iter().map(|(k, v)| (format!("wittyplay.{k}"), v.clone())).collect(),
            kind: None,
            // Left as it is: none here never takes an age rating away.
            rating: None,
        }
    }
}

impl Worker {
    /// A worker for `app`, asking the server as the module (`host`) through `rt`. `builder`
    /// replaces the sources, for tests.
    pub fn new(app: Arc<App>, host: HostClient, rt: tokio::runtime::Handle, http: Arc<dyn Http>, builder: Option<Builder>) -> Arc<Worker> {
        let http = match app.db() {
            Ok(db) => crate::online::asking(db, http),
            Err(_) => crate::online::nobody(),
        };
        Arc::new(Worker { app, host, rt, http, builder, state: Mutex::new(State::default()), cv: Condvar::new(), reading: Mutex::new(()) })
    }

    fn block<F: std::future::Future>(&self, f: F) -> F::Output {
        self.rt.block_on(f)
    }

    /// Starts the thread, once.
    pub fn start(self: &Arc<Self>) {
        {
            let mut s = lock(&self.state);
            if s.started {
                return;
            }
            s.started = true;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("wittyplay-game-details".into()).spawn(move || me.run());
        if let Err(e) = spawned {
            tracing::warn!(cat = "games", err = %e, "wittyplay: the game details worker could not start");
        }
    }

    /// Makes `start` do nothing, so a test that saves sources, unmatches a game or asks for a
    /// refresh (all of which kick the worker) is not raced by the thread; it calls `work` itself.
    #[cfg(test)]
    pub fn hold(&self) {
        lock(&self.state).started = true;
    }

    /// Says there may be new work.
    pub fn kick(self: &Arc<Self>) {
        self.start();
        let mut s = lock(&self.state);
        s.kicked = true;
        s.held = false;
        self.cv.notify_all();
    }

    /// Stops the thread.
    pub fn stop(&self) {
        lock(&self.state).stop = true;
        self.cv.notify_all();
    }

    /// The achievements source for `key`, kept while the key stays the same so that a console's
    /// list is read once. It goes out over the worker's own client.
    pub fn achievements(&self, key: &str) -> Arc<RetroAchievements> {
        let mut s = lock(&self.state);
        if let Some((k, ra)) = &s.achievements
            && k == key
        {
            return ra.clone();
        }
        let dir = crate::meta_sources::gamemeta_cache(&self.app).join("retroachievements");
        let ra = Arc::new(RetroAchievements::new(self.http.clone(), key, dir));
        s.achievements = Some((key.to_string(), ra.clone()));
        ra
    }

    /// Whether it is working now, for the module's `busy` answer.
    pub fn busy(&self) -> bool {
        lock(&self.state).running
    }

    /// Says games may be gone: the server is asked which, a little after the last of a run of
    /// events.
    pub fn prune_soon(self: &Arc<Self>) {
        self.start();
        let mut s = lock(&self.state);
        if s.prune_at.is_none() {
            s.prune_at = Some(Instant::now() + PRUNE_AFTER);
        }
        self.cv.notify_all();
    }

    fn rest(&self) {
        let mut s = lock(&self.state);
        s.running = false;
        s.phase.clear();
    }

    /// Whether to leave off: the module is stopping, or an administrator cancelled this round.
    fn halted(&self) -> bool {
        let s = lock(&self.state);
        s.stop || s.round.as_ref().is_some_and(|r| r.stop.is_cancelled())
    }

    fn count(&self, waiting: &str) -> usize {
        let Ok(db) = self.app.db() else { return 0 };
        let c = db.lock();
        c.query_row(&format!("SELECT COUNT(*) FROM wittyplay_game_details d WHERE {waiting}"), [], |r| r.get::<_, i64>(0)).unwrap_or(0)
            as usize
    }

    /// Starts a part of the round, making the round's row when this is the first with anything to
    /// do.
    fn begin(&self, phase: Phase) {
        let total = self.count(&phase.waiting());
        let round = {
            let mut s = lock(&self.state);
            s.running = true;
            s.phase = phase.id().to_string();
            s.round.clone()
        };
        if total == 0 {
            return;
        }
        let round = round.unwrap_or_else(|| {
            let stop = CancellationToken::new();
            let task = self.block(self.app.tasks.start(&self.host, "Finding out about games", stop.clone()));
            let r = Arc::new(Round { task, stop, at: Mutex::default() });
            lock(&self.state).round = Some(r.clone());
            r
        });
        *lock(&round.at) = (phase.words(), 0, total);
        self.block(round.task.progress(0, total, phase.words()));
    }

    /// Counts one game of the part of the round going on.
    fn step(&self) {
        let Some(r) = lock(&self.state).round.clone() else { return };
        let (words, done, total) = {
            let mut at = lock(&r.at);
            at.1 = (at.1 + 1).min(at.2);
            *at
        };
        self.block(r.task.progress(done, total, words));
    }

    /// Ends the round's row. When the module is stopping the server ends it itself.
    fn finish(&self) {
        let (round, stopping) = {
            let mut s = lock(&self.state);
            let r = s.round.take();
            if let Some(r) = &r {
                s.held = r.stop.is_cancelled();
            }
            (r, s.stop)
        };
        let Some(r) = round.filter(|_| !stopping) else { return };
        let result = if r.stop.is_cancelled() {
            "Stopped. The games still waiting are looked up after the next scan, or when their details are asked for."
        } else {
            "Everything that could be found out now was."
        };
        if let Some(r) = Arc::into_inner(r) {
            self.block(r.task.done(result));
        }
    }

    /// When something is next due without anyone asking: a game's retry, a picture's retry, or the
    /// prune. `None` when nothing is waiting, so the thread sleeps until kicked.
    fn next_due(&self) -> Option<Duration> {
        let now = unix_now();
        let mut due: Option<i64> = None;
        let db = self.app.db().ok()?;
        let held = lock(&self.state).held;
        if !held {
            let c = db.lock();
            let q = |sql: &str| -> Option<i64> { c.query_row(sql, [now], |r| r.get::<_, Option<i64>>(0)).ok().flatten() };
            for t in [
                q(&format!("SELECT MIN(next_try) FROM wittyplay_game_details WHERE {} AND next_try > ?", pending_where())),
                q("SELECT MIN(art_next) FROM wittyplay_game_details WHERE art_wanted = 1 AND art_next > ?"),
            ]
            .into_iter()
            .flatten()
            {
                due = Some(due.map_or(t, |d| d.min(t)));
            }
        }
        let mut wait = due.map(|t| Duration::from_secs((t - now).max(1) as u64));
        let s = lock(&self.state);
        if let Some(p) = s.prune_at {
            let w = p.saturating_duration_since(Instant::now());
            wait = Some(wait.map_or(w, |d| d.min(w)));
        }
        for (until, _) in s.paused.values().filter(|_| !held) {
            let w = until.duration_since(SystemTime::now()).unwrap_or(Duration::from_secs(1));
            wait = Some(wait.map_or(w, |d| d.min(w)));
        }
        wait
    }

    fn run(self: Arc<Self>) {
        loop {
            {
                let mut s = lock(&self.state);
                if s.stop {
                    return;
                }
                if !s.kicked {
                    drop(s);
                    let wait = self.next_due();
                    s = lock(&self.state);
                    if !s.kicked && !s.stop {
                        s = match wait {
                            Some(w) => self.cv.wait_timeout(s, w).unwrap_or_else(PoisonError::into_inner).0,
                            None => self.cv.wait(s).unwrap_or_else(PoisonError::into_inner),
                        };
                    }
                }
                if s.stop {
                    return;
                }
                s.kicked = false;
            }
            let held = lock(&self.state).held;
            let pruning = {
                let mut s = lock(&self.state);
                match s.prune_at {
                    Some(t) if t <= Instant::now() => {
                        s.prune_at = None;
                        true
                    }
                    _ => false,
                }
            };
            let me = self.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                if pruning {
                    me.prune_games();
                }
                if !held {
                    me.work();
                }
            }));
            if r.is_err() {
                tracing::error!(cat = "games", "wittyplay: finding out about games stopped");
            }
            self.finish();
            self.rest();
        }
    }

    /// Goes until there's nothing left to do right now.
    ///
    /// What WittyPlay can work out by itself comes first, for every game: a library of thousands has
    /// its names and box art within a minute or two. After that, online sources go, then pictures.
    pub fn work(&self) {
        self.go();
        self.finish();
    }

    fn go(&self) {
        self.read_keys();
        // Off: the games stay waiting, and are looked up once it is on.
        if !self.app.db().is_ok_and(|db| crate::online::online_on(&db)) {
            if let Err(e) = crate::api::library::details::refreshes_done(&self.app) {
                tracing::warn!(cat = "games", err = %e.message, "a library's refresh could not be marked as done");
            }
            return;
        }
        self.begin(Phase::Identify);
        while !self.halted() {
            match self.local_batch() {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(cat = "games", err = %e.message, "game details");
                    break;
                }
            }
        }
        self.begin(Phase::Details);
        while !self.halted() {
            self.read_keys(); // a key given meanwhile is used from the next batch
            match self.details_batch() {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(cat = "games", err = %e.message, "game details");
                    return;
                }
            }
        }
        self.begin(Phase::Pictures);
        while !self.halted() {
            match self.pictures_batch() {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(cat = "games", err = %e.message, "game pictures");
                    break;
                }
            }
        }
        if let Err(e) = crate::api::library::details::refreshes_done(&self.app) {
            tracing::warn!(cat = "games", err = %e.message, "a library's refresh could not be marked as done");
        }
        if !self.halted()
            && let Ok(l) = self.app.logos()
        {
            l.kick();
        }
    }

    // ------------------------------------------------------------ the sources

    /// Asks the server for the sources' keys again: before each batch, and when an administrator
    /// looks at the sources. A key that changed sends games to be asked again.
    pub fn read_keys(&self) -> BTreeMap<String, String> {
        let _one_at_a_time = lock(&self.reading);
        let last = lock(&self.state).keys.clone();
        let keys = self.block(read_keys(&self.host, last.as_ref()));
        lock(&self.state).keys = Some(keys.clone());
        if let Some(old) = last {
            let changed = GAME_SOURCE_KEYS.iter().any(|k| old.get(*k) != keys.get(*k) && !ACHIEVEMENT_KEYS.contains(k));
            if changed && let Err(e) = self.requeue_all() {
                tracing::warn!(cat = "games", err = %e.message, "a key changed, but the games could not be asked again");
            }
        }
        keys
    }

    /// The keys as last read, reading them the first time.
    pub fn current_keys(&self) -> BTreeMap<String, String> {
        let k = lock(&self.state).keys.clone();
        k.unwrap_or_else(|| self.read_keys())
    }

    /// The sources, reusing the last set if nothing has changed.
    pub fn sources(&self) -> Arc<SourceSet> {
        let keys = self.current_keys();
        let fresh = build_signature(&self.app, &keys);
        let mut s = lock(&self.state);
        if let Some(set) = &s.set
            && set.signature == fresh
        {
            return set.clone();
        }
        let set = Arc::new(build_set(&self.app, &keys, self.builder.as_ref()));
        s.set = Some(set.clone());
        set
    }

    fn paused_until(&self, id: &str) -> Option<SystemTime> {
        let mut s = lock(&self.state);
        match s.paused.get(id) {
            Some((until, _)) if *until > SystemTime::now() => Some(*until),
            Some(_) => {
                s.paused.remove(id);
                None
            }
            None => None,
        }
    }

    /// Remembers that a source asked to be left alone, if that's what the error means.
    fn note_pause(&self, id: &str, e: &MetaError) -> bool {
        if let MetaError::RateLimited(r) = e {
            lock(&self.state).paused.insert(id.to_string(), (r.until, r.why.clone()));
            return true;
        }
        false
    }

    // ------------------------------------------------------------ what to ask

    fn next_jobs(&self, where_: &str, n: usize, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Job>, Fail> {
        let db = self.app.db()?;
        let console: Option<String> = {
            let c = db.lock();
            c.query_row(&format!("SELECT console FROM wittyplay_game_details d WHERE {where_} ORDER BY console LIMIT 1"), args, |r| {
                r.get(0)
            })
            .ok()
        };
        let Some(console) = console else { return Ok(vec![]) };
        let mut a: Vec<&dyn rusqlite::ToSql> = args.to_vec();
        let n = n as i64;
        a.push(&console);
        a.push(&n);
        let ids = self.app.game_ids(
            &format!("SELECT item_id FROM wittyplay_game_details d WHERE {where_} AND console = ? ORDER BY item_id LIMIT ?"),
            &a,
        )?;
        let mut out = Vec::new();
        for id in ids {
            if let Some(meta) = self.app.game_row(id)? {
                out.push(Job { meta, lookup: Query::default() });
            }
        }
        Ok(out)
    }

    /// Asks the local database about games it hasn't been asked about, and applies the answers
    /// straight away. Nothing here goes over the internet, beyond fetching a console's list once.
    fn local_batch(&self) -> Result<usize, Fail> {
        let set = self.sources();
        if !set.all.contains_key("libretro") || !set.is_on("libretro") {
            return Ok(0);
        }
        let mut jobs = self.next_jobs(&unasked_locally(), 4 * BATCH, &[])?;
        if jobs.is_empty() {
            return Ok(0);
        }
        let mut done = 0;
        for j in jobs.iter_mut() {
            if self.halted() {
                return Ok(done);
            }
            self.step();
            let ok = self.describe_local(j, &set, true)?;
            if !ok {
                // The list can't be had just now, or it doesn't know this game.
                let (_, asked) = self.app.game_answers(j.meta.item_id)?;
                if !asked.contains("libretro") {
                    continue;
                }
            }
            done += 1;
        }
        Ok(done)
    }

    /// Asks the local database about one game, then the list of picture names, and applies what
    /// they said. `apply` false only saves the answers, for the caller to apply.
    pub fn describe_local(&self, j: &mut Job, set: &SourceSet, apply: bool) -> Result<bool, Fail> {
        self.identify(j);
        if !self.ask_local(j, set).1 {
            return Ok(false);
        }
        let ctx = Ctx::background().offline();
        if let Some(art) = set.all.get("libretroart").filter(|_| set.is_on("libretroart")) {
            match in_library(j.meta.library_id, || art.lookup(&ctx, &j.lookup)) {
                Ok(i) => self.app.save_game_answer(j.meta.item_id, "libretroart", Some(&i))?,
                Err(MetaError::NotFound) => self.app.save_game_answer(j.meta.item_id, "libretroart", None)?,
                Err(_) => {}
            }
        }
        if apply {
            let (answers, _) = self.app.game_answers(j.meta.item_id)?;
            self.apply_answers(j.meta.item_id, &answers_in_order(&answers, &set.on))?;
        }
        Ok(true)
    }

    fn details_batch(&self) -> Result<usize, Fail> {
        let now = unix_now();
        let mut jobs = self.next_jobs(&format!("{} AND next_try <= ?", pending_where()), BATCH, &[&now])?;
        if jobs.is_empty() {
            return Ok(0);
        }
        let set = self.sources();
        let order = fetch_order(&set.on);
        let console = jobs[0].meta.console.clone();
        for j in jobs.iter_mut() {
            self.identify(j);
        }
        // Local answers come first, so that bulk sources are asked by the name a file turned out to
        // have and not the one it was given.
        for j in jobs.iter_mut() {
            self.ask_local(j, &set);
        }
        let qs: Vec<Query> = jobs.iter().map(|j| j.lookup.clone()).collect();
        for id in &order {
            let Some(src) = set.all.get(id) else { continue };
            if src.is_preparer() && id != "libretro" && self.paused_until(id).is_none() {
                let ctx = Ctx::background().with_timeout(Duration::from_secs(300));
                if let Err(e) = src.prepare(&ctx, &console, &qs) {
                    self.note_pause(id, &e);
                    tracing::info!(cat = "games", source = id.as_str(), err = %e, "game source");
                }
            }
        }
        for j in jobs.iter() {
            if self.halted() {
                break;
            }
            if let Err(e) = self.lookup(j, &set, &order) {
                tracing::warn!(cat = "games", item = j.meta.item_id, err = %e.message, "game details");
                if self.halted() {
                    break;
                }
                // What the sources said is kept; the server is told again later, not at once and for ever.
                let wait = i64::try_from(backoff(j.meta.tries).as_secs()).unwrap_or(i64::MAX / 2);
                self.app.exec(
                    "UPDATE wittyplay_game_details SET next_try = ?, tries = tries + 1 WHERE item_id = ?",
                    &[&(unix_now() + wait), &j.meta.item_id],
                )?;
            }
            self.step();
        }
        Ok(jobs.len())
    }

    /// Asks the local database about a game, if it hasn't been asked, and says what the game
    /// should be asked about as from now on.
    fn ask_local(&self, j: &mut Job, set: &SourceSet) -> (Query, bool) {
        let Some(src) = set.all.get("libretro").filter(|_| set.is_on("libretro")) else { return (j.lookup.clone(), false) };
        let Ok((answers, done)) = self.app.game_answers(j.meta.item_id) else { return (j.lookup.clone(), false) };
        let mut info = answers.get("libretro").cloned();
        if !done.contains("libretro") {
            let ctx = Ctx::background().with_timeout(Duration::from_secs(120));
            match in_library(j.meta.library_id, || src.lookup(&ctx, &j.lookup)) {
                Ok(i) => {
                    let _ = self.app.save_game_answer(j.meta.item_id, "libretro", Some(&i));
                    info = Some(i);
                }
                Err(MetaError::NotFound) => {
                    let _ = self.app.save_game_answer(j.meta.item_id, "libretro", None);
                    return (j.lookup.clone(), false);
                }
                Err(_) => return (j.lookup.clone(), false),
            }
        }
        if let Some(i) = info
            && i.confidence >= 90
            && !i.title.is_empty()
        {
            j.lookup.title = search_title(&game_clean_title(&i.title));
        }
        (j.lookup.clone(), true)
    }

    /// Works out what's needed to ask about a game: its title and the tags in its name, and what the
    /// scan read of its file (checksums, its serial and what its header calls it).
    pub fn identify(&self, j: &mut Job) {
        let r = &mut j.meta;
        let (title, tags) = game_title_of(r);
        if kit_serial_left_over(&r.path, &r.serial) {
            r.serial.clear();
            let _ = self.app.exec("UPDATE wittyplay_game_details SET serial = '' WHERE item_id = ?", &[&r.item_id]);
        }
        let s = serial_in_name(path_base(&r.path));
        if !s.is_empty() && r.serial.is_empty() {
            r.serial = s;
        }
        let _ = self.app.exec("UPDATE wittyplay_game_details SET tags = ? WHERE item_id = ?", &[&tags, &r.item_id]);
        let q = if r.query_title.is_empty() { title } else { r.query_title.clone() }; // someone chose what this game is
        j.lookup = Query {
            console: r.console.clone(),
            title: search_title(&q),
            tags,
            crcs: r.crcs.clone(),
            size: r.crc_size,
            serial: r.serial.clone(),
            header_title: r.header_title.clone(),
            alt_crcs: r.alt_crcs.clone(),
        };
    }

    /// Asks the sources that haven't answered about this game yet, then merges.
    pub fn lookup(&self, j: &Job, set: &SourceSet, order: &[String]) -> Result<(), Fail> {
        let id = j.meta.item_id;
        let (mut answers, done) = self.app.game_answers(id)?;
        let mut retry: Option<SystemTime> = None;
        let (mut failed, mut faulted) = (false, false); // something's left to ask; and it went wrong, rather than a source asking to wait
        let mut q = j.lookup.clone();
        // Someone chose this game or a source recognised the exact file: use its name.
        for sid in order {
            if let Some(a) = answers.get(sid)
                && a.confidence >= 90
                && !a.title.is_empty()
            {
                q.title = search_title(&game_clean_title(&a.title));
                break;
            }
        }
        let later = |a: Option<SystemTime>, b: SystemTime| Some(a.map_or(b, |a| a.max(b)));
        let ctx = Ctx::background().with_timeout(Duration::from_secs(120));
        for sid in order {
            if done.contains(sid) {
                continue;
            }
            let Some(src) = set.all.get(sid) else { continue };
            if src.gaps_only() && !merge(&answers_in_order(&answers, &set.on)).gaps() {
                continue;
            }
            if let Some(until) = self.paused_until(sid) {
                retry = later(retry, until);
                failed = true;
                continue;
            }
            match in_library(j.meta.library_id, || src.lookup(&ctx, &q)) {
                Ok(i) => {
                    self.app.save_game_answer(id, sid, Some(&i))?;
                    if i.confidence >= 90 && !i.title.is_empty() {
                        q.title = search_title(&game_clean_title(&i.title));
                    }
                    answers.insert(sid.clone(), i);
                }
                Err(MetaError::NotFound) => self.app.save_game_answer(id, sid, None)?,
                Err(e @ (MetaError::NotSet | MetaError::Key)) => {
                    // Nothing to retry until the key changes, which asks everything again anyway.
                    let until = SystemTime::now() + Duration::from_secs(3600);
                    lock(&self.state).paused.insert(sid.clone(), (until, e.to_string()));
                    retry = later(retry, until);
                    failed = true;
                }
                Err(e) => {
                    if matches!(e, MetaError::Canceled) {
                        return Err(Fail::failed("the work was stopped", e));
                    }
                    if self.note_pause(sid, &e) {
                        if let Some(u) = self.paused_until(sid) {
                            retry = later(retry, u);
                        }
                    } else {
                        retry = later(retry, SystemTime::now() + backoff(j.meta.tries));
                        faulted = true;
                        tracing::info!(cat = "games", source = sid.as_str(), err = %e, "game source");
                    }
                    failed = true;
                }
            }
        }
        self.apply_answers(id, &answers_in_order(&answers, &set.on))?;
        if failed && (!faulted || j.meta.tries < 8) {
            let tries = j.meta.tries + i64::from(faulted);
            let at = retry.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            self.app.exec(
                "UPDATE wittyplay_game_details SET status = 'pending', next_try = ?, tries = ? WHERE item_id = ?",
                &[&at, &tries, &id],
            )?;
            return Ok(());
        }
        self.app.exec(
            "UPDATE wittyplay_game_details SET status = 'done', next_try = 0, tries = 0, fetched_at = ? WHERE item_id = ?",
            &[&unix_now(), &id],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------ applying answers

    /// Merges the answers and sets the result on the server's item. Scans never take away what
    /// someone chose, and neither does this: a field the owner's own files gave or a person typed
    /// stays.
    pub fn apply_answers(&self, id: i64, answers: &[Answer]) -> Result<(), Fail> {
        let f = self.merge_answers(id, answers)?;
        // First of all, so nobody it isn't for sees more of it.
        if let Some(age) = f.age {
            self.block(give_age(&self.host, &id.to_string(), age)).map_err(|p| Fail::from_host(&p))?;
        }
        if f.is_empty() {
            return Ok(());
        }
        match self.block(self.host.update_item(&id.to_string(), &f.patch())) {
            Ok(_) => Ok(()),
            Err(p) if p.status == 404 => Ok(()), // gone; the next prune forgets it
            Err(p) => Err(Fail::from_host(&p)),
        }
    }

    /// Merges the answers into the fields to set on the item, and keeps what's known beside them.
    /// Pictures are fetched later (`art_wanted`).
    pub fn merge_answers(&self, id: i64, answers: &[Answer]) -> Result<Fields, Fail> {
        let mut f = Fields::default();
        let Some(mut r) = self.app.game_row(id)? else { return Ok(f) };
        let m = merge(answers);
        let fills = |r: &GameRow, field: &str| !r.edited.contains(field);

        // What a source filled in goes when no source says it any more: one was switched off, or a
        // match changed. What someone typed is never in `applied`, so it's safe.
        let (file_title, file_tags) = game_title_of(&r);
        macro_rules! drop_if {
            ($field:expr, $undo:expr) => {
                if r.applied.remove($field) {
                    $undo
                }
            };
        }
        if m.title.is_empty() {
            drop_if!("title", f.title = Some(file_title.clone()));
        }
        if m.description.is_empty() {
            drop_if!("overview", f.clear("overview"));
        }
        if year_of(&m.released) == 0 {
            drop_if!("year", f.clear("year"));
        }
        if m.genres.is_empty() {
            drop_if!("genres", f.clear("genres"));
        }
        if m.developer.is_empty() {
            drop_if!("studio", f.clear("studio"));
        }
        if m.rating().is_none() {
            drop_if!("rating", f.clear("rating"));
        }
        if m.content_rating().is_empty() {
            drop_if!("contentRating", f.clear("contentRating"));
        }
        if m.posters.is_empty() {
            drop_if!("poster", {
                f.clear("poster");
                r.poster_ref.clear();
                r.poster_url.clear();
            });
        }
        if m.backdrops.is_empty() {
            drop_if!("backdrop", {
                f.clear("backdrop");
                r.backdrop_ref.clear();
                r.backdrop_url.clear();
            });
        }

        let accepted = m.confidence >= ACCEPT_CONFIDENCE;
        if !m.title.is_empty() && !r.edited.contains("title") && accepted {
            let (title, _) = clean_name(&m.title);
            if !title.is_empty() {
                f.title = Some(title);
                r.applied.insert("title".into());
            }
        }
        let (_, mut name_tags) = clean_name(&m.title);
        if name_tags.is_empty() {
            name_tags = m.tags.clone();
        }
        let name_tags = drop_disc_tag(&name_tags);
        if !name_tags.is_empty() && fills(&r, "tagline") {
            f.put("tagline", json!(clip_text(&name_tags, 200)));
            r.applied.insert("tagline".into());
        } else if name_tags.is_empty() && r.applied.remove("tagline") {
            if file_tags.is_empty() {
                f.clear("tagline");
            } else {
                f.put("tagline", json!(file_tags));
            }
        }
        let mut has_overview = r.edited.contains("overview");
        if !m.description.is_empty() && fills(&r, "overview") {
            f.put("overview", json!(m.description));
            r.applied.insert("overview".into());
            has_overview = true;
        }
        let y = year_of(&m.released);
        if y != 0 && fills(&r, "year") {
            f.year = Some(y as i64);
            r.applied.insert("year".into());
        }
        if !m.genres.is_empty() && fills(&r, "genres") {
            f.put("genres", json!(m.genres));
            r.applied.insert("genres".into());
        }
        if !m.developer.is_empty() && fills(&r, "studio") {
            f.put("studio", json!(m.developer));
            r.applied.insert("studio".into());
            // Only a row: nothing is looked up until an administrator has agreed to logos.
            if let Ok(l) = self.app.logos() {
                let _ = l.ensure_logo(wittyplay_meta::logos::LOGO_GAME_STUDIO, &m.developer);
            }
        }
        if let Some(v) = m.rating()
            && fills(&r, "rating")
        {
            f.put("rating", json!(v));
            r.applied.insert("rating".into());
        }
        let cr = m.content_rating();
        if !cr.is_empty() && fills(&r, "contentRating") {
            f.put("contentRating", json!(cr));
            f.age = m.youngest();
            r.applied.insert("contentRating".into());
        }
        if !m.match_source.is_empty() {
            f.put("provider", json!(format!("game:{}", m.match_source)));
            f.put("providerId", json!(m.match_id));
            r.applied.insert("provider".into());
        } else if r.applied.remove("provider") {
            f.clear("provider");
            f.clear("providerId");
        }
        // The game's other names go with the title a source gave. A title someone typed is shown as
        // they typed it, whatever a profile prefers.
        let titles = if !r.edited.contains("title") && accepted {
            game_titles_for(&m.native, &m.english, f.title.as_deref().unwrap_or(""))
        } else {
            None
        };
        match titles {
            Some(t) => {
                f.put("titles", t);
                r.applied.insert("titles".into());
            }
            None => {
                if r.applied.remove("titles") {
                    f.clear("titles");
                }
            }
        }
        // Pictures are fetched later, unless what's wanted is what's already here.
        let mut want_art = 0;
        if m.posters.first().is_some_and(|p| *p != r.poster_ref) && fills(&r, "poster") {
            want_art = 1;
        }
        if m.backdrops.first().is_some_and(|p| *p != r.backdrop_ref) && fills(&r, "backdrop") {
            want_art = 1;
        }
        let set = self.sources();
        let mut credits: Vec<Credit> = Vec::new();
        for u in &m.used {
            let Some(src) = set.all.get(u) else { continue };
            let about = src.about();
            let url = answers.iter().find(|a| &a.source == u).and_then(|a| a.info.as_ref()).map(|i| i.url.clone()).unwrap_or_default();
            credits.push(Credit { source: u.clone(), name: about.name, site: about.site, text: about.credit, license: about.license, url });
        }
        let j = |v: &dyn erased_ser::Ser| v.json();
        self.app.exec(
            "UPDATE wittyplay_game_details SET applied = ?, match_source = ?, match_id = ?, match_method = ?, confidence = ?,
             released = ?, developer = ?, publisher = ?, franchise = ?, players = ?, scores = ?, ages = ?, art = ?, credits = ?,
             poster_refs = ?, backdrop_refs = ?, poster_ref = ?, backdrop_ref = ?, poster_url = ?, backdrop_url = ?, has_overview = ?,
             art_wanted = CASE WHEN ? = 1 THEN 1 ELSE art_wanted END, art_tries = CASE WHEN ? = 1 THEN 0 ELSE art_tries END WHERE item_id = ?",
            &[
                &list_of(&r.applied),
                &m.match_source,
                &m.match_id,
                &m.match_method,
                &m.confidence,
                &m.released,
                &m.developer,
                &m.publisher,
                &m.franchise,
                &m.players,
                &j(&m.scores),
                &j(&m.ages),
                &j(&m.art),
                &j(&credits),
                &j(&m.posters),
                &j(&m.backdrops),
                &r.poster_ref,
                &r.backdrop_ref,
                &r.poster_url,
                &r.backdrop_url,
                &i64::from(has_overview),
                &want_art,
                &want_art,
                &id,
            ],
        )?;
        Ok(f)
    }

    // ------------------------------------------------------------ pictures

    fn wait_for_host(&self, host: &str) {
        let wait = {
            let mut s = lock(&self.state);
            let now = Instant::now();
            let next = s.gates.get(host).copied().unwrap_or(now);
            let wait = next.saturating_duration_since(now);
            s.gates.insert(host.to_string(), now + wait + PICTURE_GAP);
            wait
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    /// Turns a stored reference into something to fetch, and says which site it's on, without the
    /// address (which may hold a login) ever being kept.
    fn picture_address(&self, r: &str) -> Result<(String, String), PictureError> {
        if r.starts_with("ss:") {
            let set = self.sources();
            let Some(src) = set.all.get("screenscraper") else { return Err(PictureError::None) };
            return match src.picture_url(r) {
                Some(Ok(u)) => Ok((u, "screenscraper".into())),
                _ => Err(PictureError::None),
            };
        }
        if wittyplay_meta::client::web_address(r).is_empty() {
            return Err(PictureError::None);
        }
        let rest = r.split_once("://").map_or(r, |(_, x)| x);
        Ok((r.to_string(), rest.split('/').next().unwrap_or("").to_string()))
    }

    /// Keeps a picture in WittyPlay's own picture cache, and says where it is. Only real pictures
    /// are kept, however they were labelled.
    pub fn fetch_picture(&self, r: &str) -> Result<std::path::PathBuf, PictureError> {
        let dir = self.app.game_images_dir();
        for ext in crate::details::PICTURE_EXTS {
            let p = dir.join(image_name(r, ext));
            if p.is_file() {
                return Ok(p);
            }
        }
        let (address, host) = self.picture_address(r)?;
        self.wait_for_host(&host);
        let ctx = Ctx::background().with_timeout(Duration::from_secs(30));
        let res = self
            .http
            .send(&ctx, &Request::get(address), MAX_PICTURE + 1)
            .map_err(|_| PictureError::Later("the picture's site did not answer".into()))?;
        match res.status {
            404 | 410 => return Err(PictureError::None),
            200 => {}
            n => return Err(PictureError::Later(format!("the picture's site answered {n}"))),
        }
        if res.body.len() > MAX_PICTURE {
            return Err(PictureError::None);
        }
        let ext = match crate::api::library::image_type(&res.body) {
            Some("image/jpeg") => ".jpg",
            Some("image/png") => ".png",
            Some("image/webp") => ".webp",
            Some("image/gif") => ".gif",
            _ => return Err(PictureError::None),
        };
        let p = dir.join(image_name(r, ext));
        crate::files::write_file_atomic(&p, &res.body).map_err(|e| PictureError::Later(e.to_string()))?;
        Ok(p)
    }

    /// One of a game's extra pictures, fetched the first time anyone looks.
    pub fn game_art_file(&self, id: i64, n: usize) -> Result<std::path::PathBuf, PictureError> {
        let db = self.app.db().map_err(|_| PictureError::None)?;
        let art: String = db
            .lock()
            .query_row("SELECT art FROM wittyplay_game_details WHERE item_id = ?", [id], |r| r.get(0))
            .map_err(|_| PictureError::None)?;
        let refs: Vec<wittyplay_meta::types::ArtRef> = serde_json::from_str(&art).unwrap_or_default();
        let r = refs.get(n).ok_or(PictureError::None)?;
        self.fetch_picture(&r.ref_)
    }

    fn first_picture(&self, refs: &[String]) -> Result<(std::path::PathBuf, String), PictureError> {
        for r in refs {
            match self.fetch_picture(r) {
                Ok(f) => return Ok((f, r.clone())),
                Err(PictureError::None) => {}
                Err(e) => return Err(e),
            }
        }
        Err(PictureError::None)
    }

    fn pictures_batch(&self) -> Result<usize, Fail> {
        let ids = self.app.game_ids(
            "SELECT item_id FROM wittyplay_game_details WHERE art_wanted = 1 AND art_next <= ? ORDER BY item_id LIMIT ?",
            &[&unix_now(), &(BATCH as i64)],
        )?;
        for id in &ids {
            if self.halted() {
                return Ok(0);
            }
            self.item_pictures(*id);
            self.step();
        }
        Ok(ids.len())
    }

    /// Gives the server a picture from WittyPlay's cache for an item's role.
    fn put_picture(&self, item: i64, role: &str, file: &std::path::Path) -> Result<(), Fail> {
        let b = std::fs::read(file).map_err(|e| Fail::failed("the picture can't be read", e))?;
        let ct = crate::api::library::image_type(&b).unwrap_or("image/jpeg");
        self.block(self.host.put_item_picture(&item.to_string(), role, ct, b)).map(drop).map_err(|p| Fail::from_host(&p))
    }

    fn item_pictures(&self, id: i64) {
        let Ok(Some(mut r)) = self.app.game_row(id) else { return };
        let mut retry = false;
        for (field, role) in [("poster", "poster"), ("backdrop", "backdrop")] {
            let (refs, was, was_url) = if field == "poster" {
                (r.poster_refs.clone(), r.poster_ref.clone(), r.poster_url.clone())
            } else {
                (r.back_refs.clone(), r.backdrop_ref.clone(), r.backdrop_url.clone())
            };
            if refs.is_empty() || r.edited.contains(field) || (refs[0] == was && !was_url.is_empty()) {
                continue;
            }
            match self
                .first_picture(&refs)
                .and_then(|(file, rf)| self.put_picture(id, role, &file).map(|_| rf).map_err(|e| PictureError::Later(e.message)))
            {
                Ok(rf) => {
                    r.applied.insert(field.into());
                    let url = format!("item:{role}");
                    if field == "poster" {
                        r.poster_ref = rf;
                        r.poster_url = url;
                    } else {
                        r.backdrop_ref = rf;
                        r.backdrop_url = url;
                    }
                }
                Err(PictureError::None) => {}
                Err(PictureError::Later(e)) => {
                    retry = true;
                    tracing::debug!(cat = "games", item = id, err = e.as_str(), "game picture");
                }
            }
        }
        let applied = list_of(&r.applied);
        if retry {
            let next = unix_now() + 30 * 60;
            let _ = self.app.exec(
                "UPDATE wittyplay_game_details SET applied = ?, poster_ref = ?, backdrop_ref = ?, poster_url = ?, backdrop_url = ?, art_tries = art_tries + 1,
                 art_wanted = CASE WHEN art_tries >= 6 THEN 0 ELSE 1 END, art_next = ? WHERE item_id = ?",
                &[&applied, &r.poster_ref, &r.backdrop_ref, &r.poster_url, &r.backdrop_url, &next, &id],
            );
            return;
        }
        let _ = self.app.exec(
            "UPDATE wittyplay_game_details SET applied = ?, poster_ref = ?, backdrop_ref = ?, poster_url = ?, backdrop_url = ?, art_wanted = 0, art_tries = 0 WHERE item_id = ?",
            &[&applied, &r.poster_ref, &r.backdrop_ref, &r.poster_url, &r.backdrop_url, &id],
        );
    }

    // ------------------------------------------------------------ what people ask for

    /// Makes one source's game the answer for this game, with the rest asked again about it by that
    /// name. `lock` keeps automatic work away from it from then on.
    pub fn choose(&self, g: &Game, source: &str, id: &str, lock_it: bool) -> Result<(), ChooseError> {
        let set = self.sources();
        let src = set.all.get(source).ok_or(ChooseError::Source(MetaError::NotFound))?;
        let ctx = Ctx::background().with_timeout(Duration::from_secs(30));
        let mut info = src.fetch(&ctx, &g.console, id).map_err(ChooseError::Source)?;
        info.method = METHOD_MANUAL.into();
        info.confidence = 100;
        self.app.ensure_row(g).map_err(ChooseError::Fail)?;
        let f = |e: Fail| ChooseError::Fail(e);
        self.app.exec("DELETE FROM wittyplay_game_answers WHERE item_id = ?", &[&g.id]).map_err(f)?;
        self.app.save_game_answer(g.id, source, Some(&info)).map_err(f)?;
        self.app
            .exec(
                "UPDATE wittyplay_game_details SET status = 'pending', next_try = 0, tries = 0, locked = ?, query_title = ?, poster_ref = '', backdrop_ref = '' WHERE item_id = ?",
                &[&i64::from(lock_it), &game_clean_title(&info.title), &g.id],
            )
            .map_err(f)?;
        self.apply_answers(g.id, &[Answer { source: source.to_string(), info: Some(info) }]).map_err(f)?;
        Ok(())
    }

    /// Changes whether a match is locked.
    pub fn set_locked(&self, g: &Game, on: bool) -> Result<(), Fail> {
        self.app.ensure_row(g)?;
        self.app.exec("UPDATE wittyplay_game_details SET locked = ? WHERE item_id = ?", &[&i64::from(on), &g.id])?;
        Ok(())
    }

    /// Forgets a match someone says is wrong: nothing is filled in from sources until asked again,
    /// or a match is chosen. The game stays locked so it isn't refound.
    pub fn clear_match(&self, g: &Game) -> Result<(), Fail> {
        self.app.ensure_row(g)?;
        let Some(r) = self.app.game_row(g.id)? else { return Ok(()) };
        self.app.exec("DELETE FROM wittyplay_game_answers WHERE item_id = ?", &[&g.id])?;
        let mut f = Fields::default();
        let (title, tags) = game_title_of(&r);
        for field in ["title", "tagline", "overview", "year", "genres", "studio", "rating", "contentRating", "poster", "backdrop", "titles"]
        {
            if !r.applied.contains(field) {
                continue;
            }
            match field {
                "title" => f.title = Some(title.clone()),
                "tagline" if !tags.is_empty() => f.put("tagline", json!(tags)),
                _ => f.clear(field),
            }
        }
        if r.applied.contains("provider") {
            f.clear("provider");
            f.clear("providerId");
        }
        if !f.is_empty() {
            match self.block(self.host.update_item(&g.id.to_string(), &f.patch())) {
                Ok(_) => {}
                Err(p) if p.status == 404 => {}
                Err(p) => return Err(Fail::from_host(&p)),
            }
        }
        self.app.exec(
            "UPDATE wittyplay_game_details SET status = 'done', locked = 1, applied = '', query_title = '', match_source = '', match_id = '', match_method = '', confidence = 0,
             released = '', developer = '', publisher = '', franchise = '', players = 0, scores = '', ages = '', art = '', credits = '', poster_refs = '', backdrop_refs = '',
             poster_ref = '', backdrop_ref = '', poster_url = '', backdrop_url = '', has_overview = 0, art_wanted = 0 WHERE item_id = ?",
            &[&g.id],
        )?;
        Ok(())
    }

    /// Asks every source about a game again, and downloads its pictures again. A locked or chosen
    /// match keeps its game: the source's own id is asked for, rather than the name being searched
    /// again.
    pub fn refresh(self: &Arc<Self>, g: &Game) -> Result<(), ChooseError> {
        let f = |e: Fail| ChooseError::Fail(e);
        self.app.ensure_row(g).map_err(f)?;
        let manual: Option<(String, String)> = {
            let db = self.app.db().map_err(f)?;
            db.lock()
                .query_row(
                    "SELECT s.source, s.source_id FROM wittyplay_game_details m JOIN wittyplay_game_answers s ON s.item_id = m.item_id AND s.method = 'manual' WHERE m.item_id = ?",
                    [g.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok()
        };
        if let Some((source, id)) = manual.filter(|(s, i)| !s.is_empty() && !i.is_empty())
            && let Some(src) = self.sources().all.get(&source)
        {
            let ctx = Ctx::background().with_timeout(Duration::from_secs(30));
            let mut info = src.fetch(&ctx, &g.console, &id).map_err(ChooseError::Source)?;
            info.method = METHOD_MANUAL.into();
            info.confidence = 100;
            self.app.save_game_answer(g.id, &source, Some(&info)).map_err(f)?;
        }
        // Refreshing a game means reading its file again too, and downloading its pictures again.
        self.app.refresh_details(&[g.id], true).map_err(f)
    }

    /// Asks again about whatever hasn't answered yet, after the list of sources or their keys
    /// changed. Sources that have already answered aren't asked again, and order changes are merged
    /// here and now. Locked games stay as they are.
    pub fn requeue_all(&self) -> Result<(), Fail> {
        let r = self.app.exec("UPDATE wittyplay_game_details SET status = 'pending', next_try = 0, tries = 0 WHERE locked = 0", &[]);
        lock(&self.state).paused.clear();
        {
            let mut s = lock(&self.state);
            if s.started {
                s.kicked = true;
                self.cv.notify_all();
            }
        }
        r.map(|_| ())
    }

    /// Forgets every answer and starts again. Choices people made stay.
    pub fn refetch_all(&self) -> Result<(), Fail> {
        self.app.exec(
            "DELETE FROM wittyplay_game_answers WHERE method <> 'manual' AND item_id IN (SELECT item_id FROM wittyplay_game_details WHERE locked = 0)",
            &[],
        )?;
        self.requeue_all()
    }

    /// Asks every source in use about a name, for someone choosing a match.
    pub fn search(&self, console: &str, title: &str) -> (Vec<Candidate>, Vec<String>) {
        let set = self.sources();
        let ctx = Ctx::background().with_timeout(Duration::from_secs(30));
        let results: Vec<(String, String, Result<Vec<Candidate>, MetaError>)> = std::thread::scope(|sc| {
            let hs: Vec<_> = set
                .on
                .iter()
                .filter_map(|id| set.all.get(id).map(|s| (id.clone(), s.clone())))
                .map(|(id, src)| {
                    let (ctx, console, title) = (ctx.clone(), console.to_string(), title.to_string());
                    sc.spawn(move || {
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| src.search(&ctx, &console, &title)))
                            .unwrap_or_else(|_| Err(MetaError::other("it stopped")));
                        (id, src.about().name, r)
                    })
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let (mut out, mut failed) = (Vec::new(), Vec::new());
        for (id, name, r) in results {
            match r {
                Ok(c) => out.extend(c),
                Err(MetaError::NotFound) => {}
                Err(_) => {
                    let _ = id;
                    failed.push(name);
                }
            }
        }
        out.sort_by_key(|c| std::cmp::Reverse(c.score));
        out.truncate(40);
        if let Some(art) = set.art.as_ref().filter(|_| set.is_on("libretroart")) {
            art.decorate(&ctx, console, &mut out);
        }
        (out, failed)
    }

    /// The pictures (covers, or `backdrop`s) the sources that are on have for a game, as (the
    /// source's name, the picture's reference), and the names of the sources that couldn't answer.
    /// A source that already matched the game is asked for that match again; the others are asked
    /// what the game's file is.
    pub fn art_offers(&self, g: &Game, backdrop: bool) -> Result<ArtOffers, Fail> {
        self.app.ensure_row(g)?;
        let Some(meta) = self.app.game_row(g.id)? else { return Ok(Default::default()) };
        let mut job = Job { meta, lookup: Query::default() };
        self.identify(&mut job);
        let (answers, _) = self.app.game_answers(g.id)?;
        let set = self.sources();
        let ctx = Ctx::background().with_timeout(Duration::from_secs(30));
        let library = job.meta.library_id;
        let results: Vec<(String, Result<Info, MetaError>)> = std::thread::scope(|sc| {
            let hs: Vec<_> = set
                .on
                .iter()
                .filter_map(|id| set.all.get(id).map(|s| (id.clone(), s.clone())))
                .map(|(id, src)| {
                    let name = src.about().name;
                    let known = answers.get(&id).map(|i| i.id.clone()).filter(|i| !i.is_empty());
                    let paused = self.paused_until(&id).is_some();
                    let (ctx, console, query) = (ctx.clone(), g.console.clone(), job.lookup.clone());
                    sc.spawn(move || {
                        let r = if paused {
                            Err(MetaError::other("it asked to be left alone for now"))
                        } else {
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                in_library(library, || match &known {
                                    Some(k) => src.fetch(&ctx, &console, k),
                                    None => src.lookup(&ctx, &query),
                                })
                            }))
                            .unwrap_or_else(|_| Err(MetaError::other("it stopped")))
                        };
                        (name, r)
                    })
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let (mut out, mut failed) = (Vec::new(), Vec::new());
        for (name, r) in results {
            match r {
                Ok(i) => {
                    let (first, more) = if backdrop { (i.backdrop, i.more_backdrops) } else { (i.poster, i.more_posters) };
                    out.extend(std::iter::once(first).chain(more).filter(|r| !r.is_empty()).take(8).map(|r| (name.clone(), r)));
                }
                Err(MetaError::NotFound) => {}
                Err(e) => {
                    tracing::info!(cat = "games", source = name.as_str(), err = %e, "a source couldn't offer pictures");
                    failed.push(name);
                }
            }
        }
        Ok((out, failed))
    }

    /// Forgets games the server no longer has, after a scan or a library or item went.
    pub fn prune_games(&self) {
        let Ok(ids) =
            self.app.game_ids("SELECT item_id FROM wittyplay_game_details UNION SELECT item_id FROM wittyplay_game_pictures", &[])
        else {
            return;
        };
        let mut gone = Vec::new();
        for chunk in ids.chunks(500) {
            let list = chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            let page =
                self.block(self.host.list_items(&witty::host::ListItemsParams { ids: Some(list), limit: Some(500), ..Default::default() }));
            let Ok(page) = page else { return }; // the server can't say: nothing goes
            let have: std::collections::BTreeSet<i64> = page.items.iter().filter_map(|i| i.id.parse().ok()).collect();
            for id in chunk {
                if have.contains(id) {
                    continue;
                }
                // Not listed: only gone if the server says there's no such item.
                if matches!(self.block(self.host.get_item(&id.to_string(), &Default::default())), Err(p) if p.status == 404) {
                    gone.push(*id);
                }
            }
        }
        if !gone.is_empty() {
            let _ = self.app.forget_games(&gone);
            tracing::info!(cat = "games", games = gone.len(), "wittyplay: forgot games the server no longer has");
        }
    }

    /// How the work is going, for `GET /gamemeta/status`.
    pub fn status(&self) -> Value {
        let (running, phase, paused) = {
            let s = lock(&self.state);
            let mut p: Vec<(String, i64, String)> = s
                .paused
                .iter()
                .filter(|(_, (u, _))| *u > SystemTime::now())
                .map(|(id, (u, why))| (id.clone(), u.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64), why.clone()))
                .collect();
            p.sort();
            (s.running, s.phase.clone(), p)
        };
        let mut st = json!({"running": running, "phase": phase, "total": 0, "pending": 0, "matched": 0, "byChecksum": 0, "pictures": 0, "withPoster": 0, "withDetails": 0,
            "consoles": {}, "paused": paused.iter().map(|(s, u, w)| json!({"source": s, "until": u, "why": w})).collect::<Vec<_>>()});
        let Ok(db) = self.app.db() else { return st };
        let c = db.lock();
        let Ok(mut q) = c.prepare(
            "SELECT console, COUNT(*), SUM(status = 'pending'), SUM(confidence >= ?), SUM(match_method IN ('checksum', 'serial')),
             SUM(art_wanted = 1), SUM(poster_url <> '' OR (',' || edited || ',') LIKE '%,poster,%'), SUM(has_overview = 1)
             FROM wittyplay_game_details WHERE path <> '' AND console <> ? GROUP BY 1",
        ) else {
            return st;
        };
        let Ok(rows) = q.query_map(params![ACCEPT_CONFIDENCE, TEST_CONSOLE], |r| {
            Ok((
                r.get::<_, String>(0)?,
                [
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(7)?.unwrap_or(0),
                ],
            ))
        }) else {
            return st;
        };
        for (console, n) in rows.flatten() {
            for (k, v) in ["total", "pending", "matched", "byChecksum", "pictures", "withPoster", "withDetails"].iter().zip(n) {
                st[*k] = json!(st[*k].as_i64().unwrap_or(0) + v);
            }
            st["consoles"][console] = json!({"total": n[0], "matched": n[2], "byChecksum": n[3]});
        }
        st
    }

    /// Tells whether an administrator's source list or keys let any source that takes a key run.
    pub fn keys_set(&self) -> bool {
        let keys = self.current_keys();
        GAME_SOURCE_KEYS
            .iter()
            .any(|k| !matches!(*k, "ssDevId" | "ssDevPassword" | "retroAchievementsKey") && keys.get(*k).is_some_and(|v| !v.is_empty()))
    }

    /// The saved keys, for a source test.
    pub fn builder(&self) -> Option<&Builder> {
        self.builder.as_ref()
    }

    /// The app.
    pub fn app(&self) -> &Arc<App> {
        &self.app
    }
}

/// Why choosing a match or refreshing a game failed.
pub enum ChooseError {
    /// A source said no.
    Source(MetaError),
    /// WittyPlay's own trouble.
    Fail(Fail),
}

impl ChooseError {
    /// The refusal to answer with.
    pub fn into_fail(self) -> Fail {
        match self {
            ChooseError::Source(e) => Fail::new(source_status(&e), "PLAY502", source_message(&e)),
            ChooseError::Fail(f) => f,
        }
    }
}

fn build_signature(app: &App, keys: &BTreeMap<String, String>) -> String {
    let mut sig = String::new();
    for k in GAME_SOURCE_KEYS {
        sig.push_str(&format!("{k}={}\n", keys.get(k).map_or("", String::as_str)));
    }
    for o in saved_source_order(app) {
        sig.push_str(&o.id);
        if o.on {
            sig.push('+');
        }
    }
    sig
}

/// What a game's other names come to, from what the sources said: tags left off as from the title,
/// and nothing that only repeats the title. `None` when there's nothing to keep.
pub fn game_titles_for(native: &str, english: &str, title: &str) -> Option<Value> {
    let clean = |s: &str| {
        let s = clean_name(s).0;
        let s = s.trim().to_string();
        if s.to_lowercase() == title.to_lowercase() { String::new() } else { s }
    };
    let (n, e) = (clean(native), clean(english));
    if n.is_empty() && e.is_empty() {
        return None;
    }
    Some(json!({"native": n, "english": e}))
}

/// The serial of the open PSP kit's stand-in, on an eboot: kept by an earlier version, which took
/// it for the game it names.
pub fn kit_serial_left_over(path: &str, serial: &str) -> bool {
    serial == wittyplay_gameid::PSP_KIT_SERIAL && path.to_lowercase().ends_with(".pbp")
}

/// Seconds since 1970.
pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

mod erased_ser {
    use serde::Serialize;

    /// Something that can be written as JSON text.
    pub trait Ser {
        fn json(&self) -> String;
    }

    impl<T: Serialize> Ser for T {
        fn json(&self) -> String {
            serde_json::to_string(self).unwrap_or_default()
        }
    }
}

const _: () = {
    let _ = PENDING;
    let _ = DONE;
};
