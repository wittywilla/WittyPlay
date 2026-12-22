// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Long work as rows of the server's Tasks page: finding out about games, and conversions. Each
//! row says how far the work has got, and an administrator can cancel it there.
//!
//! A row only shows the work. When the server won't make one, the work goes on without.

use crate::gameitem::clip_text;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use witty::host::{HostClient, TaskNew, TaskPatch, TaskPatchState};

/// The least time between two reports of one task.
const EVERY: Duration = Duration::from_secs(1);
/// The most a detail or a result may hold.
const WORDS: usize = 200;

#[derive(Default)]
struct Open {
    /// What stops each open task.
    tasks: HashMap<String, CancellationToken>,
    /// Cancelled before the answer that named the task was read.
    early: HashSet<String>,
}

/// The module's open tasks.
#[derive(Default)]
pub struct Tasks(Mutex<Open>);

impl Tasks {
    fn lock(&self) -> MutexGuard<'_, Open> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes a row for work that `stop` stops.
    pub async fn start(self: &Arc<Self>, host: &HostClient, title: &str, stop: CancellationToken) -> Task {
        let made = host.create_task(&TaskNew { title: title.into(), detail: None, cancellable: Some(true) }).await;
        let id = match made {
            Ok(t) => t.id,
            Err(e) => {
                tracing::warn!(cat = "games", task = title, err = %e, "the server didn't make a task to show this work");
                String::new()
            }
        };
        if !id.is_empty() {
            let mut open = self.lock();
            if open.early.remove(&id) {
                stop.cancel();
            }
            open.tasks.insert(id.clone(), stop);
        }
        Task { id, host: host.clone(), all: self.clone(), told: Mutex::new(None) }
    }

    /// `task.cancelled`: an administrator used the row's cancel button.
    pub fn on_cancelled(&self, data: &serde_json::Value) {
        let id = data.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        let mut open = self.lock();
        match open.tasks.get(id) {
            Some(stop) => stop.cancel(),
            None => {
                open.early.insert(id.to_string());
            }
        }
    }
}

/// One row, while its work goes on.
pub struct Task {
    /// The server's id for it, or "" when there is no row.
    pub id: String,
    host: HostClient,
    all: Arc<Tasks>,
    told: Mutex<Option<(Instant, String)>>,
}

impl Task {
    /// Says how far the work has got: `done` of `total`, and what it is on. At most once a second,
    /// except for the first word on something new.
    pub async fn progress(&self, done: usize, total: usize, phase: &str) {
        if self.id.is_empty() {
            return;
        }
        {
            let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            if told.as_ref().is_some_and(|(at, last)| last == phase && at.elapsed() < EVERY) {
                return;
            }
            *told = Some((Instant::now(), phase.to_string()));
        }
        let detail = if total > 0 { format!("{phase}: {done} of {total}") } else { phase.to_string() };
        let progress = (total > 0).then(|| (done as f64 / total as f64).clamp(0.0, 1.0));
        self.patch(TaskPatch { progress, detail: Some(clip_text(&detail, WORDS)), ..Default::default() }).await;
    }

    /// Ends the row: the work was done, or stopped as asked.
    pub async fn done(self, result: &str) {
        self.end(TaskPatchState::Done, result).await;
    }

    /// Ends the row: the work failed.
    pub async fn failed(self, why: &str) {
        self.end(TaskPatchState::Failed, why).await;
    }

    async fn end(self, state: TaskPatchState, result: &str) {
        if self.id.is_empty() {
            return;
        }
        self.all.lock().tasks.remove(&self.id);
        self.patch(TaskPatch { state: Some(state), result: Some(clip_text(result, WORDS)), ..Default::default() }).await;
    }

    async fn patch(&self, p: TaskPatch) {
        if let Err(e) = self.host.patch_task(&self.id, &p).await {
            tracing::debug!(cat = "games", task = %self.id, err = %e, "the server didn't take a task's progress");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testhost::{Bare, serve};
    use serde_json::json;
    use witty::Problem;
    use witty::host::{HostApi, TaskMade};

    /// A task's title, and every word about it.
    type Row = (String, Vec<TaskPatch>);

    /// A server's Tasks page.
    #[derive(Clone, Default)]
    pub(crate) struct Page(pub Arc<Mutex<Vec<Row>>>);

    impl Page {
        pub(crate) fn make(&self, body: TaskNew) -> TaskMade {
            let mut all = self.0.lock().unwrap();
            assert_eq!(body.cancellable, Some(true));
            all.push((body.title, Vec::new()));
            TaskMade { id: format!("t{}", all.len()) }
        }
        pub(crate) fn patch(&self, id: &str, body: TaskPatch) {
            self.0.lock().unwrap()[id[1..].parse::<usize>().unwrap() - 1].1.push(body);
        }
        /// The last word on a task: its state and result.
        pub(crate) fn ended(&self, n: usize) -> (Option<TaskPatchState>, String) {
            let all = self.0.lock().unwrap();
            let last = all[n].1.last().cloned().unwrap_or_default();
            (last.state, last.result.unwrap_or_default())
        }
    }

    impl HostApi for Page {
        type Ctx = ();
        async fn create_task(&self, (): (), body: TaskNew) -> Result<TaskMade, Problem> {
            Ok(self.make(body))
        }
        async fn patch_task(&self, (): (), id: String, body: TaskPatch) -> Result<(), Problem> {
            self.patch(&id, body);
            Ok(())
        }
    }

    /// A row moves at most once a second, says a new phase at once, and ends with its result.
    #[tokio::test]
    async fn a_task_says_how_far_it_has_got() {
        let page = Page::default();
        let (_d, host) = serve(page.clone()).await;
        let tasks = Arc::new(Tasks::default());
        let t = tasks.start(&host, "Finding out about games", CancellationToken::new()).await;
        for n in 0..50 {
            t.progress(n, 200, "Details").await;
        }
        t.progress(1, 4, "Pictures").await;
        t.done("Found out about 200 games.").await;
        let all = page.0.lock().unwrap().clone();
        let said: Vec<_> = all[0].1.iter().map(|p| (p.progress, p.detail.clone().unwrap_or_default())).collect();
        assert_eq!(said, [(Some(0.0), "Details: 0 of 200".into()), (Some(0.25), "Pictures: 1 of 4".into()), (None, String::new())]);
        assert_eq!(page.ended(0), (Some(TaskPatchState::Done), "Found out about 200 games.".into()));
        assert!(tasks.lock().tasks.is_empty(), "an ended task was kept");
    }

    /// The row's cancel button stops the work, even when the news of it comes first; another task's
    /// doesn't.
    #[tokio::test]
    async fn cancelling_stops_the_work() {
        let (_d, host) = serve(Page::default()).await;
        let tasks = Arc::new(Tasks::default());
        let (a, b, c) = (CancellationToken::new(), CancellationToken::new(), CancellationToken::new());
        let _a = tasks.start(&host, "One", a.clone()).await;
        let _b = tasks.start(&host, "Two", b.clone()).await;
        tasks.on_cancelled(&json!({"id": "t1"}));
        assert!(a.is_cancelled() && !b.is_cancelled());
        tasks.on_cancelled(&json!({"id": "t3"}));
        let _c = tasks.start(&host, "Three", c.clone()).await;
        assert!(c.is_cancelled(), "a task cancelled before its id was known went on");
    }

    /// Work goes on when the server makes no row for it.
    #[tokio::test]
    async fn no_row_is_no_reason_to_stop() {
        let (_d, host) = serve(Bare).await;
        let t = Arc::new(Tasks::default()).start(&host, "Work", CancellationToken::new()).await;
        assert!(t.id.is_empty());
        t.progress(1, 2, "Details").await;
        t.done("Done.").await;
    }
}
