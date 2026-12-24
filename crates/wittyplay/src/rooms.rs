// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The host's closed rooms, where every game's runner runs: `startRoom`, `stopRoom` and the event
//! `room.ended`, behind [`wittyplay_stream::room::Rooms`]. A server that can't make a room starts
//! no game, and says what it lacks.

use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::Duration;
use witty::host::{HostClient, RoomEnded, RoomEndedWhy, RoomRead, RoomStart, RoomWrite};
use wittyplay_stream::room::{self, Ask, Boxed, Closer, Ended, Grant, Room, RoomControl, Rooms};

/// The room's name in `rooms` of witty.json.
pub const RUNNER_ROOM: &str = "runner";
/// The host waits this long for the module to open a room's channel.
const CHANNEL_WAIT: Duration = Duration::from_secs(10);
/// The most memory witty.json lets that room have, in MB.
const MOST_MEMORY_MB: i64 = 8192;
/// Ends told before their `startRoom` had answered that are remembered.
const EARLY: usize = 32;

/// How one room's end reaches whoever waits for it.
#[derive(Default)]
struct Slot {
    ended: Mutex<Option<RoomEnded>>,
    told: Condvar,
    /// We asked for it to end.
    stopped: AtomicBool,
}

impl Slot {
    fn tell(&self, e: RoomEnded) {
        *lock(&self.ended) = Some(e);
        self.told.notify_all();
    }
}

#[derive(Default)]
struct Table {
    running: HashMap<String, Weak<Slot>>,
    early: VecDeque<RoomEnded>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The rooms of the server this module runs under.
pub struct HostRooms {
    host: HostClient,
    data: PathBuf,
    table: Mutex<Table>,
    support: Mutex<Option<Result<(), String>>>,
    /// Whether a room here can have shared memory of its own.
    shared_memory: AtomicBool,
}

impl HostRooms {
    /// Rooms asked of `host`, which must act as the module itself, over the module's data folder.
    pub fn new(host: HostClient, data: PathBuf) -> Self {
        Self { host, data, table: Mutex::default(), support: Mutex::default(), shared_memory: AtomicBool::new(false) }
    }

    /// What the server last said about closing rooms; `None` before it has been asked.
    pub fn known_support(&self) -> Option<Result<(), String>> {
        lock(&self.support).clone()
    }

    /// Says what the server answered about closing rooms, without one to ask.
    #[cfg(test)]
    pub(crate) fn answered(&self, support: Result<(), String>) {
        *lock(&self.support) = Some(support);
    }

    /// The event `room.ended`.
    pub fn on_ended(&self, data: &serde_json::Value) {
        let Ok(e) = serde_json::from_value::<RoomEnded>(data.clone()) else { return };
        let mut t = lock(&self.table);
        match t.running.remove(&e.id).and_then(|w| w.upgrade()) {
            Some(slot) => slot.tell(e),
            None => {
                t.early.push_back(e);
                if t.early.len() > EARLY {
                    t.early.pop_front();
                }
            }
        }
    }

    async fn ask_support(&self) -> Result<(), String> {
        let said = match self.host.get_room_support().await {
            Ok(s) if s.available => {
                self.shared_memory.store(s.shared_memory, Ordering::Release);
                Ok(())
            }
            Ok(s) => Err(missing_words(&s.missing)),
            Err(p) => Err(missing_words(&[said(&p)])),
        };
        *lock(&self.support) = Some(said.clone());
        said
    }

    /// A path in the data folder as the host takes it: relative, with forward slashes.
    fn in_data(&self, path: &Path) -> Result<String, String> {
        let no = || format!("{} isn't in WittyPlay's data folder, so a game can't be given it", path.display());
        let below = path.strip_prefix(&self.data).map_err(|_| no())?;
        let mut parts = Vec::new();
        for c in below.components() {
            let Component::Normal(p) = c else { return Err(no()) };
            parts.push(p.to_str().ok_or_else(no)?);
        }
        if parts.is_empty() {
            return Err(no());
        }
        Ok(parts.join("/"))
    }

    fn request(&self, ask: &Ask) -> Result<RoomStart, String> {
        let read = ask
            .read
            .iter()
            .map(|g| {
                Ok(match g {
                    Grant::Native { name, .. } => RoomRead { native: Some(name.clone()), ..RoomRead::default() },
                    Grant::Item { item, file, .. } => RoomRead { item: Some(item.clone()), file: Some(*file), ..RoomRead::default() },
                    Grant::Data(path) => RoomRead { data: Some(self.in_data(path)?), ..RoomRead::default() },
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(RoomStart {
            room: RUNNER_ROOM.into(),
            args: ask.args.clone(),
            read,
            write: Some(RoomWrite { data: self.in_data(&ask.write)? }),
            home: ask.home.then_some(true),
            memory_mb: (ask.memory_mb > 0).then_some(ask.memory_mb.min(MOST_MEMORY_MB)),
            seconds: None,
            gpu: ask.gpu.then_some(true),
            // Emulators write the code they run.
            jit: Some(true),
            // Where there is none of its own, the game runs without.
            shared_memory: (ask.shared_memory && self.shared_memory.load(Ordering::Acquire)).then_some(true),
        })
    }

    async fn open(&self, ask: Ask) -> Result<Room, String> {
        self.ask_support().await?;
        let request = self.request(&ask)?;
        // The host takes only a folder that is there.
        std::fs::create_dir_all(&ask.write).map_err(|e| format!("The game's save folder couldn't be made: {e}"))?;
        let started = self.host.start_room(&request).await.map_err(|p| format!("The server couldn't start this game: {}", said(&p)))?;
        let slot = Arc::new(Slot::default());
        {
            let mut t = lock(&self.table);
            t.running.retain(|_, w| w.strong_count() > 0);
            match t.early.iter().position(|e| e.id == started.id) {
                Some(at) => {
                    if let Some(e) = t.early.remove(at) {
                        slot.tell(e);
                    }
                }
                None => {
                    t.running.insert(started.id.clone(), Arc::downgrade(&slot));
                }
            }
        }
        let connected = tokio::time::timeout(CHANNEL_WAIT, witty::socket::connect(&started.channel)).await;
        let stream = match connected {
            Ok(Ok(s)) if started.read.len() == ask.read.len() => s,
            other => {
                let why = match other {
                    Ok(Err(e)) => e.to_string(),
                    Err(_) => "it didn't open in time".into(),
                    Ok(Ok(_)) => "the server described the game's room wrongly".into(),
                };
                let _ = self.host.stop_room(&started.id).await;
                return Err(format!("The server started this game but it couldn't be reached: {why}"));
            }
        };
        let (input, output, closer) = room::channel(stream);
        let ctl = Arc::new(HostRoom { host: self.host.clone(), id: started.id, slot, closer, rt: tokio::runtime::Handle::current() });
        Ok(Room { input, output, read: started.read, write: started.write.unwrap_or_default(), ctl })
    }
}

impl Rooms for HostRooms {
    fn support(&self) -> Boxed<'_, Result<(), String>> {
        Box::pin(self.ask_support())
    }

    fn start(&self, ask: Ask) -> Boxed<'_, Result<Room, String>> {
        Box::pin(self.open(ask))
    }
}

struct HostRoom {
    host: HostClient,
    id: String,
    slot: Arc<Slot>,
    closer: Closer,
    rt: tokio::runtime::Handle,
}

impl RoomControl for HostRoom {
    fn stop(&self) {
        if self.slot.stopped.swap(true, Ordering::AcqRel) || self.ended() {
            self.closer.close();
            return;
        }
        self.closer.close();
        let (host, id) = (self.host.clone(), self.id.clone());
        self.rt.spawn(async move {
            if let Err(p) = host.stop_room(&id).await {
                tracing::debug!(cat = "games", err = %said(&p), "a game's room couldn't be ended");
            }
        });
    }

    fn ended(&self) -> bool {
        lock(&self.slot.ended).is_some()
    }

    fn wait(&self, limit: Duration) -> Ended {
        let (got, _) =
            self.slot.told.wait_timeout_while(lock(&self.slot.ended), limit, |e| e.is_none()).unwrap_or_else(PoisonError::into_inner);
        ended_as(got.as_ref(), self.slot.stopped.load(Ordering::Acquire))
    }
}

/// What a room's end means for the game in it. `None`: the server never said.
fn ended_as(e: Option<&RoomEnded>, stopped: bool) -> Ended {
    let Some(e) = e else { return Ended { failed: !stopped, ..Ended::default() } };
    let why = match e.why {
        RoomEndedWhy::Memory => Some("The game was ended because it needed more memory than it is allowed."),
        RoomEndedWhy::Time => Some("The game was ended because it had run longer than a game is allowed to."),
        RoomEndedWhy::Module => Some("The game was ended because WittyPlay was stopped, or may no longer run games on this server."),
        RoomEndedWhy::Ended | RoomEndedWhy::Stopped | RoomEndedWhy::Crashed => None,
    };
    let failed = match e.why {
        RoomEndedWhy::Ended => e.code != Some(0),
        RoomEndedWhy::Stopped => !stopped,
        RoomEndedWhy::Memory | RoomEndedWhy::Time | RoomEndedWhy::Crashed | RoomEndedWhy::Module => true,
    };
    Ended { failed, code: e.code, why: why.map(str::to_string), log: e.log.clone() }
}

fn said(p: &witty::Problem) -> String {
    if p.detail.is_empty() { p.title.clone() } else { p.detail.clone() }
}

/// The refusal a person reads when this server can't close a room.
pub fn missing_words(missing: &[String]) -> String {
    let mut out = "Games can't start: this server can't run them in a closed room.".to_string();
    for m in missing {
        out.push(' ');
        out.push_str(m.trim());
    }
    out
}

#[cfg(test)]
#[path = "rooms_tests.rs"]
mod tests;
