// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What happens beside the window: the module runs, is asked and answers, on other threads. What comes of it wakes
//! the window.

use crate::{
    artwork::{self, Read},
    play::Step,
    start::{self, Game},
};
use axum::{
    body::Body,
    http::{Request, header},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    time::Duration,
};
use tokio::runtime::Runtime;
use witty_api::Problem;
use witty_app::{App, Door, Event, Place, Setup};
use witty_shell::Waker;

/// The most that is read of an answer of the module's.
const LONGEST: usize = 16 << 20;

/// Something came of the work.
pub enum Done {
    /// The module runs, or can't. Why not is in words.
    Started(Result<App, String>),
    /// The module's views have an address, or why they can't. It comes before [`Done::Started`].
    Door(Result<Door, String>),
    /// Something happened in the app.
    Happened(Event),
    /// A page is there, for the entry of the trail with this number.
    Place(u64, Result<Place, String>),
    /// A page changed, or why it couldn't.
    Again(u64, Result<(), String>),
    /// What a page answered.
    Answer(u64, Box<witty_app::Done>),
    /// The starter games were added (the place to go) or removed (nothing), or why not.
    Starter(Result<String, String>),
    /// The games played last.
    Recent(Vec<Game>),
    /// Whether games are looked up online now, or why that couldn't be changed.
    Lookups(bool, Option<String>),
    /// Why no game can start here. Empty: they can.
    Rooms(String),
    Picture(String, Option<Read>),
    /// Something to say, and whether it is bad.
    Say(String, bool),
    /// A file to keep where the person chooses, by this name.
    Save(String, Vec<u8>),
    /// Something of the game with this number.
    Play(u64, Step),
}

/// Tells the window about a game.
pub type Tell = Arc<dyn Fn(u64, Step) + Send + Sync>;

/// The threads, and where what they did arrives.
pub struct Work {
    runtime: Runtime,
    sender: Sender<Done>,
    arrived: Receiver<Done>,
    waker: Waker,
}

/// A problem in plain words.
pub fn said(p: &Problem) -> String {
    if p.detail.is_empty() { p.title.clone() } else { format!("{}. {}", p.title.trim_end_matches('.'), p.detail) }
}

/// The module said no.
#[derive(Debug)]
pub struct Refused {
    /// Why, for a person.
    pub words: String,
}

/// Asks the module for something, as the person this app is for.
pub async fn call(app: &App, method: &str, path: &str, body: Option<Value>) -> Result<Value, Refused> {
    let ask = Request::builder().method(method).uri(path).header(header::CONTENT_TYPE, "application/json");
    let ask = ask.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).map_err(|e| Refused { words: e.to_string() })?;
    let answer = app.host().request(Some(app.person()), ask).await.map_err(|p| Refused { words: said(&p) })?;
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), LONGEST).await.map_err(|e| Refused { words: e.to_string() })?;
    let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if status.is_success() {
        return Ok(value);
    }
    let words = ["detail", "error", "text", "message", "title"].iter().find_map(|k| value[*k].as_str().filter(|w| !w.is_empty()));
    Err(Refused { words: words.map_or_else(|| format!("WittyPlay answered with {status}."), str::to_owned) })
}

/// Why the system can't close a game in a room of its own, or nothing.
async fn rooms(app: &App) -> String {
    match app.host().client(Some(app.person())).get_room_support().await {
        Ok(s) if s.available => String::new(),
        Ok(s) => format!(
            "Games can't start on this computer yet. The programs that run them are only started in a closed room, and this system has none to offer. {}",
            s.missing.join(" ")
        ),
        Err(p) => format!("Games can't start on this computer yet. {}", said(&p)),
    }
}

/// The module's switch for looking games up online.
const ONLINE: &str = "/gamemeta/online";

/// Turns the module's switch on or off, and says how it stands.
async fn look_up(app: &App, on: bool) -> Result<bool, String> {
    let now = call(app, "PUT", ONLINE, Some(json!({"on": on}))).await.map_err(|r| r.words)?;
    now["on"].as_bool().filter(|now| *now == on).ok_or_else(|| "The module kept its own choice.".into())
}

/// How the switch stands. The module starts with it on; here it starts off, and only the person turns it on.
async fn looks_up(app: &App) -> Result<bool, String> {
    let now = call(app, "GET", ONLINE, None).await.map_err(|r| r.words)?;
    match (now["chosen"].as_bool(), now["on"].as_bool()) {
        (Some(true), Some(on)) => Ok(on),
        _ => look_up(app, false).await,
    }
}

/// The module in its folder, ready to run.
fn setup(module: &Path, data: &Path) -> Result<Setup, String> {
    #[cfg(feature = "testcore")]
    let module = &testcore::folder(module, data)?;
    let setup = Setup::open(module, Some(data.to_owned()))?;
    #[cfg(feature = "testcore")]
    let setup = testcore::on(setup);
    Ok(setup)
}

/// The module's built-in test core and its made-up console, which a released app doesn't have.
#[cfg(feature = "testcore")]
mod testcore {
    use std::path::{Path, PathBuf};
    use witty_app::Setup;

    /// A copy of the module that finds the made-up console's files too.
    pub fn folder(module: &Path, data: &Path) -> Result<PathBuf, String> {
        let to = data.join("module-for-testing");
        let words = |e: std::io::Error| format!("The module can't be copied for testing: {e}");
        let _ = std::fs::remove_dir_all(&to);
        copy(module, &to).map_err(words)?;
        let file = to.join("witty.json");
        let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).map_err(words)?).map_err(|e| e.to_string())?;
        if let Some(all) = manifest.pointer_mut("/extends/scan/extensions").and_then(|v| v.as_array_mut()) {
            all.push(".wittytest".into());
        }
        std::fs::write(&file, manifest.to_string()).map_err(words)?;
        Ok(to)
    }

    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let (path, to) = (entry.path(), to.join(entry.file_name()));
            if path.is_dir() {
                copy(&path, &to)?;
            } else {
                std::fs::copy(&path, &to)?;
            }
        }
        Ok(())
    }

    /// Its program is started with the test core on.
    pub fn on(mut setup: Setup) -> Setup {
        setup.env.insert("WMS_GAMING_TESTCORE".into(), "1".into());
        setup
    }
}

impl Work {
    /// Starts the threads, and the module on one of them.
    pub fn new(module: PathBuf, data: PathBuf, waker: Waker) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(4).thread_name("play").build()?;
        let (sender, arrived) = channel();
        let work = Self { runtime, sender, arrived, waker };
        let tell = work.teller();
        work.go(async move {
            // Starting reads and writes files, and the host wants the runtime around it.
            let started = tokio::task::block_in_place(|| App::start(setup(&module, &data)?));
            let app = match started {
                Ok(app) => app,
                Err(e) => return tell(Done::Started(Err(e))),
            };
            // Before anyone can add a game: the module would ask about it at once.
            let online = match looks_up(&app).await {
                Ok(online) => online,
                Err(why) => {
                    app.stop().await;
                    return tell(Done::Started(Err(format!(
                        "Looking games up online can't be switched off, so nothing was started. {why}"
                    ))));
                }
            };
            let mut events = app.events();
            let door = Door::open(&app, |url| {
                if let Err(e) = open::that_detached(url) {
                    log::warn!("The link couldn't be opened: {e}");
                }
            });
            tell(Done::Door(door.await.map_err(|e| format!("The games world can't be shown: {e}"))));
            tell(Done::Started(Ok(app.clone())));
            tell(Done::Lookups(online, None));
            for note in app.notes() {
                tell(Done::Say(note, true));
            }
            tell(Done::Rooms(rooms(&app).await));
            while let Some(e) = events.next().await {
                tell(Done::Happened(e));
            }
        });
        Ok(work)
    }

    /// What tells the window something.
    fn teller(&self) -> impl Fn(Done) + Clone + Send + Sync + 'static {
        let (sender, waker) = (self.sender.clone(), self.waker.clone());
        move |done| {
            // Nobody listens once the window has closed.
            if sender.send(done).is_ok() {
                waker.wake();
            }
        }
    }

    /// What tells the window about games.
    pub fn player(&self) -> Tell {
        let tell = self.teller();
        Arc::new(move |number, step| tell(Done::Play(number, step)))
    }

    /// Does something on another thread.
    pub fn go(&self, what: impl Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(what);
    }

    /// Does something, and tells the window what came of it.
    pub fn ask(&self, what: impl Future<Output = Done> + Send + 'static) {
        let tell = self.teller();
        self.go(async move { tell(what.await) });
    }

    /// Turns looking games up online on or off.
    pub fn look_up(&self, app: &App, on: bool) {
        let app = app.clone();
        self.ask(async move {
            match look_up(&app, on).await {
                Ok(on) => Done::Lookups(on, None),
                Err(why) => Done::Lookups(!on, Some(why)),
            }
        });
    }

    /// Asks how that stands: the module's settings have the switch too.
    pub fn looks_up(&self, app: &App) {
        let app = app.clone();
        self.ask(async move {
            match looks_up(&app).await {
                Ok(on) => Done::Lookups(on, None),
                Err(why) => Done::Say(format!("It can't be said whether games are looked up online: {why}"), true),
            }
        });
    }

    /// Looks up the games played last.
    pub fn recent(&self, app: &App) {
        let app = app.clone();
        self.ask(async move {
            match call(&app, "GET", "/games/recent?limit=6", None).await {
                Ok(v) => {
                    let mut games = start::games(&v);
                    for g in games.iter_mut().filter(|g| g.console.is_empty()) {
                        if let Ok(check) = call(&app, "GET", &format!("/games/{}/check", g.id), None).await {
                            g.console = check["consoleName"].as_str().unwrap_or_default().to_owned();
                        }
                    }
                    Done::Recent(games)
                }
                Err(r) => {
                    log::warn!("The games played last aren't there: {}", r.words);
                    Done::Recent(vec![])
                }
            }
        });
    }

    /// Reads a picture at the size it is shown at.
    pub fn picture(&self, app: &App, url: String, size: (u32, u32)) {
        let app = app.clone();
        self.ask(async move {
            let read = match app.read(&url).await {
                Ok(bytes) => tokio::task::spawn_blocking(move || artwork::read(&bytes, size)).await.ok().flatten(),
                Err(p) => {
                    log::warn!("A picture isn't there: {}", said(&p));
                    None
                }
            };
            Done::Picture(url, read)
        });
    }

    /// What arrived since the last time.
    pub fn arrived(&self) -> Vec<Done> {
        self.arrived.try_iter().collect()
    }

    /// Hands files or places over to the app. Each comes back as something that happened.
    pub fn hand(&self, app: &App, what: Vec<String>) {
        let _in = self.runtime.enter();
        app.hand(what);
    }

    /// Adds a folder of games. The app looks through it while it goes on.
    pub fn add_folder(&self, app: &App, path: &Path) -> Result<(), String> {
        let _in = self.runtime.enter();
        app.add_folder("", "", path)
    }

    /// Waits for something as the app ends, and not for long.
    pub fn finish(&self, what: impl Future<Output = ()>) {
        self.runtime.block_on(async { drop(tokio::time::timeout(Duration::from_secs(10), what).await) });
    }
}
