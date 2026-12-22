// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The scans of games libraries going on now. The server walks a library and says how far it has
//! got (`library.scan.*`, about once a second); what WittyPlay makes of the files it is sent on the
//! way says which consoles they hold. Nothing here asks on a timer: the first page that wants to
//! know after the module starts asks the server once, for scans that began before it was up.

use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use witty::host::HostClient;

/// The library kind WittyPlay's games are in.
pub const LIBRARY_KIND: &str = "games";

/// One library's scan, as far as it has got.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Scan {
    /// The server's id for this scan.
    #[serde(skip)]
    pub id: String,
    /// Files looked at.
    pub files: i64,
    /// Files taken in as items.
    pub items: i64,
    /// The games WittyPlay found in the files it was sent.
    pub found: usize,
    /// Of those, how many for each console.
    pub consoles: BTreeMap<String, usize>,
}

/// Every library being scanned, by its id.
#[derive(Default)]
pub struct Scans {
    now: Mutex<BTreeMap<String, Scan>>,
    /// The libraries whose scan was asked for as a full one.
    full: Mutex<std::collections::BTreeSet<String>>,
    /// The server has been asked about scans that began before the module did.
    asked: AtomicBool,
}

fn text<'a>(data: &'a Value, key: &str) -> &'a str {
    data.get(key).and_then(Value::as_str).unwrap_or_default()
}

impl Scans {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Scan>> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `library.scan.started` and `library.scan.progress`. An event of a library that holds
    /// something else is kept too, as it doesn't say; a page matches ids with the games libraries.
    pub fn on_progress(&self, data: &Value) {
        let library = text(data, "library");
        if library.is_empty() {
            return;
        }
        let mut now = self.lock();
        let s = now.entry(library.to_string()).or_default();
        if s.id != text(data, "scan") {
            // Files can be sent before the news of the scan they're part of: what they held counts.
            let early = if s.id.is_empty() { std::mem::take(s) } else { Scan::default() };
            *s = Scan { id: text(data, "scan").to_string(), ..early };
        }
        let n = |key: &str| data.get(key).and_then(Value::as_i64);
        s.files = n("done").unwrap_or(s.files);
        s.items = n("found").unwrap_or(s.items);
    }

    /// `library.scan.finished`: the scan ended, or was cancelled.
    pub fn on_finished(&self, data: &Value) {
        self.forget(text(data, "library"));
    }

    /// Lets go of a library's scan.
    pub fn forget(&self, library: &str) {
        self.lock().remove(library);
        self.full.lock().unwrap_or_else(PoisonError::into_inner).remove(library);
    }

    /// Notes that the scan asked for is a full one.
    pub fn note_full(&self, library: &str) {
        self.full.lock().unwrap_or_else(PoisonError::into_inner).insert(library.to_string());
    }

    /// Whether the scan going on was asked for as a full one.
    pub fn is_full(&self, library: &str) -> bool {
        self.full.lock().unwrap_or_else(PoisonError::into_inner).contains(library)
    }

    /// Counts games found in the files of a library's scan.
    pub fn note_games<'a>(&self, library: &str, consoles: impl IntoIterator<Item = &'a str>) {
        let mut now = self.lock();
        for c in consoles {
            let s = now.entry(library.to_string()).or_default();
            s.found += 1;
            *s.consoles.entry(c.to_string()).or_default() += 1;
        }
    }

    /// Whether nothing is being scanned.
    pub fn idle(&self) -> bool {
        self.lock().is_empty()
    }

    /// A library's scan, when one is going on.
    pub fn of(&self, library: &str) -> Option<Scan> {
        self.lock().get(library).cloned()
    }

    /// Asks the server, once, about scans that began before the module could hear of them.
    /// `module` asks as the module, so what one person may see doesn't decide what is known.
    pub async fn catch_up(&self, module: &HostClient) {
        if self.asked.swap(true, Ordering::SeqCst) {
            return;
        }
        let Ok(libs) = module.list_libraries().await else {
            self.asked.store(false, Ordering::SeqCst);
            return;
        };
        for l in libs.libraries.iter().filter(|l| l.kind == LIBRARY_KIND && l.scanning) {
            let Ok(s) = module.get_library_scan(&l.id).await else { continue };
            if s.running {
                let mut now = self.lock();
                let at = now.entry(l.id.clone()).or_default();
                if at.id.is_empty() {
                    (at.id, at.files, at.items) = (s.scan.unwrap_or_default(), s.done, s.found);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testhost::serve;
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use witty::Problem;
    use witty::host::{HostApi, Libraries, Library, LibraryScan};

    /// The server's news moves a scan on, a new scan starts from nothing, and an ended one is gone.
    #[test]
    fn scans_follow_the_servers_news() {
        let s = Scans::default();
        s.on_progress(&json!({"library": "3", "scan": "a"}));
        assert_eq!(s.of("3").unwrap(), Scan { id: "a".into(), ..Default::default() });
        s.note_games("3", ["nes", "nes", "gb"]);
        s.on_progress(&json!({"library": "3", "scan": "a", "done": 40, "found": 12}));
        let at = s.of("3").unwrap();
        assert_eq!((at.files, at.items, at.found, at.consoles["nes"]), (40, 12, 3, 2));
        s.on_progress(&json!({"library": "3", "scan": "b"}));
        assert_eq!(s.of("3").unwrap(), Scan { id: "b".into(), ..Default::default() }, "a new scan kept the last one's counts");
        s.on_finished(&json!({"library": "3", "scan": "b", "added": 4}));
        assert!(s.of("3").is_none());
    }

    /// Files judged before the news of their scan arrives still count.
    #[test]
    fn files_can_come_before_the_news() {
        let s = Scans::default();
        s.note_games("3", ["nes"]);
        s.on_progress(&json!({"library": "3", "scan": "a", "done": 1, "found": 0}));
        assert_eq!((s.of("3").unwrap().found, s.of("3").unwrap().files), (1, 1));
    }

    #[derive(Clone, Default)]
    struct Server(Arc<AtomicUsize>);

    impl HostApi for Server {
        type Ctx = ();
        async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
            self.0.fetch_add(1, Ordering::SeqCst);
            let lib = |id: &str, kind: &str, scanning| Library { id: id.into(), kind: kind.into(), scanning, ..Default::default() };
            Ok(Libraries { libraries: vec![lib("1", "games", true), lib("2", "games", false), lib("3", "movies", true)] })
        }
        async fn get_library_scan(&self, (): (), id: String) -> Result<LibraryScan, Problem> {
            assert_eq!(id, "1", "only a games library being scanned is asked about");
            Ok(LibraryScan { running: true, scan: Some("s".into()), done: 7, found: 5, ..Default::default() })
        }
    }

    /// A scan that began before the module did is asked about once.
    #[tokio::test]
    async fn a_scan_already_going_is_asked_about_once() {
        let server = Server::default();
        let (_d, host) = serve(server.clone()).await;
        let s = Scans::default();
        s.catch_up(&host).await;
        s.catch_up(&host).await;
        assert_eq!(server.0.load(Ordering::SeqCst), 1);
        assert_eq!((s.of("1").unwrap().files, s.of("1").unwrap().items), (7, 5));
        assert!(s.of("2").is_none() && s.of("3").is_none());
    }
}
