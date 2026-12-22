// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One container per session, held to a limit, and ended when it sits idle or runs too long.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::{DEFAULT_STOP, Error, Info, LABEL_EMU, LABEL_MANAGED, LABEL_SESSION, LABEL_USER, Runtime, Spec, check, local_image};

/// Containers at once, unless set.
pub const DEFAULT_MAX_CONTAINERS: usize = 2;
/// With no input for this long a container is stopped, unless set.
pub const DEFAULT_IDLE: Duration = Duration::from_secs(10 * 60);
/// However busy, never longer than this, unless set.
pub const DEFAULT_LIFETIME: Duration = Duration::from_secs(6 * 60 * 60);
const REAP_EVERY: Duration = Duration::from_secs(15);
const OP_TIMEOUT: Duration = Duration::from_secs(60);

/// A clock, for tests.
pub type NowFn = Arc<dyn Fn() -> Instant + Send + Sync>;

/// What looks like key material in what an emulator prints: a long run of hex after a word ending in `key`
/// (Switch emulators print their keys' names, and sometimes their values).
static KEY_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(key[^\n0-9a-f]{0,16})[0-9a-f]{32,}").unwrap());

/// Hides key material in what an emulator printed, before it reaches a log.
pub fn redact_keys(s: &str) -> String {
    KEY_RUN.replace_all(s, "${1}[hidden]").into_owned()
}

struct Inner {
    paused: bool,
    last_active: Instant,
    reason: String,
    last_log: String,
}

/// One session's container.
pub struct Container {
    /// The session's id.
    pub session_id: String,
    /// The person's id.
    pub user_id: String,
    /// The container's id.
    pub id: String,
    /// What was known when it started.
    pub info: Info,
    /// When it started.
    pub started: Instant,
    inner: Mutex<Inner>,
    done: watch::Sender<bool>,
}

impl Container {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The end of what an emulator said before it ended by itself, for the log.
    pub fn last_log(&self) -> String {
        self.lock().last_log.clone()
    }

    /// Waits until the container has been stopped and removed.
    pub async fn done(&self) {
        let mut rx = self.done.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    /// Whether the container has been stopped and removed.
    pub fn is_done(&self) -> bool {
        *self.done.borrow()
    }

    /// Says why it ended: `stopped`, `idle`, `lifetime`, `exited`, `replaced` (the same person started
    /// another), `unwatched`.
    pub fn reason(&self) -> String {
        self.lock().reason.clone()
    }

    /// Whether the emulator is frozen.
    pub fn paused(&self) -> bool {
        self.lock().paused
    }

    fn finish(&self, why: &str) {
        {
            let mut g = self.lock();
            if g.reason.is_empty() {
                g.reason = why.to_string();
            }
        }
        self.done.send_replace(true);
    }
}

struct State {
    sessions: HashMap<String, Arc<Container>>,
    starting: usize,
}

/// Runs one container per session, holds them to a limit, and ends those that sit idle or run too long. It owns
/// only containers carrying WittyPlay's labels.
pub struct Lifecycle {
    /// Where containers run.
    pub rt: Arc<dyn Runtime>,
    /// Containers at once; [`DEFAULT_MAX_CONTAINERS`] if 0.
    pub max: usize,
    /// With no input for this long, it's stopped; [`DEFAULT_IDLE`] if zero.
    pub idle: Duration,
    /// However busy, never longer; [`DEFAULT_LIFETIME`] if zero.
    pub max_lifetime: Duration,
    /// Pulls the image before each create (it's pinned, so a cache hit is free).
    pub pull: bool,
    /// The clock; for tests.
    pub now: Option<NowFn>,

    state: Mutex<State>,
    run_once: AtomicBool,
}

struct Starting<'a>(&'a Lifecycle);

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        self.0.state().starting -= 1;
    }
}

impl Lifecycle {
    /// A lifecycle with the defaults, over a runtime.
    pub fn new(rt: Arc<dyn Runtime>) -> Self {
        Lifecycle {
            rt,
            max: 0,
            idle: Duration::ZERO,
            max_lifetime: Duration::ZERO,
            pull: false,
            now: None,
            state: Mutex::new(State { sessions: HashMap::new(), starting: 0 }),
            run_once: AtomicBool::new(false),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> Instant {
        match &self.now {
            Some(f) => f(),
            None => Instant::now(),
        }
    }

    fn max(&self) -> usize {
        if self.max > 0 { self.max } else { DEFAULT_MAX_CONTAINERS }
    }

    fn idle(&self) -> Duration {
        if self.idle > Duration::ZERO { self.idle } else { DEFAULT_IDLE }
    }

    fn lifetime(&self) -> Duration {
        if self.max_lifetime > Duration::ZERO { self.max_lifetime } else { DEFAULT_LIFETIME }
    }

    /// Removes every container carrying WittyPlay's label that this lifecycle didn't start: what a crash or a
    /// killed module left. Run it once, at startup. Returns how many it removed, and the failures if any.
    pub async fn sweep_orphans(&self) -> (usize, Option<Error>) {
        let list = match self.rt.list(&[(LABEL_MANAGED.to_string(), "true".to_string())].into()).await {
            Ok(l) => l,
            Err(e) => return (0, Some(e)),
        };
        let mine: std::collections::HashSet<String> = self.state().sessions.values().map(|c| c.id.clone()).collect();
        let mut removed = 0;
        let mut errs: Option<Error> = None;
        for c in list {
            if mine.contains(&c.id) || c.labels.get(LABEL_MANAGED).map(String::as_str) != Some("true") {
                continue;
            }
            tracing::info!(
                id = short(&c.id),
                session = c.labels.get(LABEL_SESSION).map(String::as_str).unwrap_or(""),
                "docker: removing a container left from before"
            );
            if c.running {
                let _ = self.rt.stop(&c.id, Duration::from_secs(5)).await;
            }
            if let Err(e) = self.rt.remove(&c.id).await {
                errs = Error::join(errs, Some(e));
                continue;
            }
            removed += 1;
        }
        (removed, errs)
    }

    /// Creates and starts the container for a session. A session has one container: starting it again stops the
    /// old one first. Run it to completion (spawn it): a start that is dropped halfway can leave a container
    /// behind, which [`Lifecycle::sweep_orphans`] finds at the next start.
    pub async fn start(&self, s: &Spec) -> Result<Arc<Container>, Error> {
        check(s)?;
        let sid = s.labels.get(LABEL_SESSION).cloned().unwrap_or_default();
        let user = s.labels.get(LABEL_USER).cloned().unwrap_or_default();
        if self.get(&sid).is_some() {
            let _ = self.stop(&sid).await;
        }
        // One game at a time for each person, as with cores: starting another ends the one before.
        if let Some(old) = self.for_user(&user)
            && !user.is_empty()
        {
            let _ = self.stop_because(&old.session_id, "replaced").await;
        }
        {
            let mut st = self.state();
            if st.sessions.len() + st.starting >= self.max() {
                return Err(Error::Busy);
            }
            st.starting += 1;
        }
        let _starting = Starting(self);

        if self.pull && !s.local && !local_image(&s.image) {
            self.rt.pull(&s.image).await.map_err(|e| e.context(format!("pulling {}", s.image)))?;
        }
        let id = self.rt.create(s).await?;
        // From here on, a failure must not leave the container behind.
        let cleanup = || async {
            let _ = tokio::time::timeout(OP_TIMEOUT, self.rt.remove(&id)).await;
        };
        if let Err(e) = self.rt.start(&id).await {
            cleanup().await;
            return Err(e);
        }
        let info = match self.rt.inspect(&id).await {
            Ok(i) => i,
            Err(e) => {
                cleanup().await;
                return Err(e);
            }
        };
        let now = self.now();
        let (tx, _) = watch::channel(false);
        let c = Arc::new(Container {
            session_id: sid.clone(),
            user_id: user,
            id: id.clone(),
            info,
            started: now,
            inner: Mutex::new(Inner { paused: false, last_active: now, reason: String::new(), last_log: String::new() }),
            done: tx,
        });
        self.state().sessions.insert(sid.clone(), c.clone());
        tracing::info!(
            session = sid,
            emulator = s.labels.get(LABEL_EMU).map(String::as_str).unwrap_or(""),
            id = short(&id),
            local = s.local,
            host = s.host,
            "docker: emulator started"
        );
        Ok(c)
    }

    /// A session's container, if it has one.
    pub fn get(&self, session_id: &str) -> Option<Arc<Container>> {
        self.state().sessions.get(session_id).cloned()
    }

    /// How many containers are running.
    pub fn count(&self) -> usize {
        self.state().sessions.len()
    }

    /// Notes someone playing, which holds off the idle limit.
    pub fn touch(&self, session_id: &str) {
        if let Some(c) = self.get(session_id) {
            c.lock().last_active = self.now();
        }
    }

    /// The container a person is playing in, if any.
    pub fn for_user(&self, user: &str) -> Option<Arc<Container>> {
        self.state().sessions.values().find(|c| c.user_id == user).cloned()
    }

    /// Freezes a session's emulator. A paused session still counts against the limit, and is still stopped when
    /// it has sat for as long as an idle one may.
    pub async fn pause(&self, session_id: &str) -> Result<(), Error> {
        self.set_paused(session_id, true).await
    }

    /// Lets a paused emulator go on.
    pub async fn resume(&self, session_id: &str) -> Result<(), Error> {
        self.set_paused(session_id, false).await
    }

    async fn set_paused(&self, session_id: &str, paused: bool) -> Result<(), Error> {
        let c = self.get(session_id).ok_or(Error::NoContainer)?;
        if c.lock().paused == paused {
            return Ok(());
        }
        if paused {
            self.rt.pause(&c.id).await?;
        } else {
            self.rt.unpause(&c.id).await?;
        }
        let mut g = c.lock();
        g.paused = paused;
        g.last_active = self.now();
        Ok(())
    }

    /// Stops and removes a session's container.
    pub async fn stop(&self, session_id: &str) -> Result<(), Error> {
        self.stop_inner(session_id, "stopped").await
    }

    /// [`Lifecycle::stop`] with a reason of the caller's.
    pub async fn stop_because(&self, session_id: &str, why: &str) -> Result<(), Error> {
        self.stop_inner(session_id, why).await
    }

    async fn stop_inner(&self, session_id: &str, why: &str) -> Result<(), Error> {
        let c = self.state().sessions.remove(session_id).ok_or(Error::NoContainer)?;
        tracing::info!(
            session = session_id,
            reason = why,
            ran = ?self.now().saturating_duration_since(c.started).as_secs(),
            "docker: stopping an emulator"
        );
        let result = async {
            if c.paused() {
                let _ = self.rt.unpause(&c.id).await; // a frozen process can't be asked to stop
            }
            let stopped = self.rt.stop(&c.id, DEFAULT_STOP).await.err();
            let removed = self.rt.remove(&c.id).await.err();
            match removed {
                Some(r) => Err(Error::join(stopped, Some(r)).unwrap_or(Error::Message(String::new()))),
                None => Ok(()),
            }
        }
        .await;
        c.finish(why);
        result
    }

    /// Ends every container, as the module goes away.
    pub async fn stop_all(self: &Arc<Self>) {
        let ids: Vec<String> = self.state().sessions.keys().cloned().collect();
        let mut set = tokio::task::JoinSet::new();
        for id in ids {
            let me = self.clone();
            set.spawn(async move {
                let _ = me.stop(&id).await;
            });
        }
        while set.join_next().await.is_some() {}
    }

    /// Ends what has sat idle or run too long, and forgets what has exited by itself. The background loop calls
    /// it; a test calls it with a clock of its own.
    pub async fn reap(&self) {
        let now = self.now();
        let all: Vec<Arc<Container>> = self.state().sessions.values().cloned().collect();
        for c in all {
            let last = c.lock().last_active;
            if now.saturating_duration_since(c.started) > self.lifetime() {
                tracing::info!(session = c.session_id, "docker: a container reached its longest time");
                let _ = self.stop_inner(&c.session_id, "lifetime").await;
            } else if now.saturating_duration_since(last) > self.idle() {
                tracing::info!(session = c.session_id, "docker: stopping an unattended container");
                let _ = self.stop_inner(&c.session_id, "idle").await;
            } else {
                self.look(&c).await;
            }
        }
    }

    /// Looks now whether a session's container has ended by itself, and forgets it when it has, for something of its
    /// that just closed: the background loop would be seconds away.
    pub async fn check(&self, session: &str) {
        let c = self.state().sessions.get(session).cloned();
        if let Some(c) = c {
            self.look(&c).await;
        }
    }

    async fn look(&self, c: &Container) {
        let Some(info) = self.rt.inspect(&c.id).await.ok().filter(|i| !i.running) else { return };
        tracing::info!(session = c.session_id, state = info.state, "docker: a container ended by itself");
        // What it said last is the only clue to why, and it goes with the container.
        if let Ok(mut out) = self.rt.logs(&c.id, 40).await {
            if out.len() > 4096 {
                let mut at = out.len() - 4096;
                while !out.is_char_boundary(at) {
                    at += 1;
                }
                out = out[at..].to_string();
            }
            c.lock().last_log = redact_keys(&out);
        }
        let _ = self.stop_inner(&c.session_id, "exited").await;
    }

    /// Reaps until `cancel` is triggered. It's started once, however often it's called.
    pub fn run(self: &Arc<Self>, cancel: CancellationToken) {
        if self.run_once.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(REAP_EVERY);
            t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            t.tick().await;
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = t.tick() => {
                        let _ = tokio::time::timeout(OP_TIMEOUT, me.reap()).await;
                    }
                }
            }
        });
    }
}

fn short(id: &str) -> &str {
    if id.len() > 12 { &id[..12] } else { id }
}
