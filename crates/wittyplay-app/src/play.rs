// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Playing a game: it is made ready and started, its picture and sound come over the module's stream, and keys,
//! the mouse, fingers and controllers go back. A menu over it has everything else.

pub mod hands;
pub mod line;
mod menu;
mod sound;
mod touch;
mod wire;

use crate::{
    parts::{self, Draw, Kind, Press},
    work::{Refused, Tell, Work, call},
};
use hands::{Hot, Shortcuts, State, Way};
use line::{Frame, Heard, Newest, Say};
use menu::Menu;
use serde_json::{Value, json};
pub use sound::SILENT;
use sound::Sound;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc::UnboundedSender, watch};
use touch::Hold;
use wire::{Controls, Save, Session, Spots, Values};
use witty_app::App;
use witty_paint::{Effects, Fit, Pixels, Placement, Video};
use witty_scene::{Access, Fill, Paint, Rect, Rgba, Role, Scene, TextMeasure, TextStyle, Theme};
use witty_shell::{Held, Input, MOUSE, Phase, Rumble, Viewport, Waker};

/// All that is held is said again this often, as nothing on the line is sent twice.
const AGAIN: Duration = Duration::from_millis(250);
/// How long the menu button stays after the mouse moved.
const POINTED: Duration = Duration::from_secs(3);
/// How often a lost line is joined again.
const TRIES: u32 = 4;

/// Which game, and how it starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    pub item: String,
    /// Go on from where it was left.
    pub resume: bool,
    /// Start from this save.
    pub slot: Option<i64>,
    /// Usual settings, no cheats and no patches.
    pub safe: bool,
}

impl Want {
    /// From what the player's view is given. A game goes on where it was left unless its address says otherwise.
    pub fn of(params: &serde_json::Map<String, Value>) -> Option<Self> {
        let words = |k: &str| match params.get(k)? {
            Value::String(s) => Some(s.clone()).filter(|s| !s.is_empty()),
            Value::Null => None,
            other => Some(other.to_string()),
        };
        let on = |k: &str| words(k).map(|v| v == "1" || v == "true");
        Some(Self {
            item: words("item").or_else(|| words("id"))?,
            resume: on("resume").unwrap_or(true),
            slot: words("slot").and_then(|s| s.parse().ok()).filter(|s| *s > 0),
            safe: on("safe").unwrap_or(false),
        })
    }
}

/// Something that came of the work for a game.
pub enum Step {
    /// How much of it is ready, when that is known.
    Preparing(Option<f32>),
    /// It runs.
    Ready(Box<Ready>),
    /// It can't start.
    Refused(Cannot),
    Heard(Heard),
    /// The saves there are.
    Saves(Vec<Save>),
    /// What was done to it, and what came of it.
    Did(After, Result<Value, String>),
    /// It ended, and is saved.
    Left,
}

/// Why a game can't start, and the place in the app that helps, when one does.
pub struct Cannot {
    why: String,
    to: String,
}

/// What a running game comes with.
pub struct Ready {
    session: Session,
    controls: Controls,
    values: Values,
}

/// What an action was for.
#[derive(Clone, Debug)]
pub enum After {
    Nothing,
    Say(&'static str),
    Speed,
    /// The saves are others now.
    Saved,
    Screens,
}

/// What the player asks of the window.
#[derive(Debug, Default)]
pub struct Wish {
    /// Something to say, and whether it is bad.
    pub say: Option<(String, bool)>,
    pub fullscreen: bool,
    /// The player closes now.
    pub close: bool,
    /// Where the app goes then.
    pub go: String,
    pub rumbles: Vec<Rumble>,
}

impl Wish {
    fn say(words: impl Into<String>, bad: bool) -> Self {
        Self { say: Some((words.into(), bad)), ..Self::default() }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Coming(&'static str, Option<f32>),
    Playing,
    /// It can't go on: a title, why, and the place in the app that helps, when one does.
    Stopped {
        title: String,
        why: String,
        to: String,
    },
    Leaving,
}

struct Pad {
    held: Held,
    port: u8,
    way: Way,
    motors: [f32; 2],
}

/// An open game.
pub struct Play {
    /// Which of the games opened since the app started: what came for another is old.
    pub number: u64,
    /// The lights of the world's ground, behind the menu.
    pub lights: [Rgba; 3],
    want: Want,
    tell: Tell,
    app: App,
    waker: Waker,
    stage: Stage,
    session: Session,
    controls: Controls,
    values: Values,
    line: Option<UnboundedSender<Say>>,
    turn: Option<watch::Sender<i32>>,
    newest: Newest,
    frame: Option<Arc<Frame>>,
    sound: Arc<Sound>,
    tries: u32,
    // The picture, as the stream describes it.
    aspect: f32,
    turns: i32,
    // Hands.
    keyboard: Way,
    shortcuts: Shortcuts,
    keys: BTreeSet<String>,
    hot: BTreeMap<String, Hot>,
    taps: Vec<(&'static str, Instant)>,
    pads: Vec<Pad>,
    /// Controllers that are still held from the menu say nothing until they are let go.
    settling: bool,
    fingers: BTreeMap<u64, (Hold, f32, f32)>,
    sent: BTreeMap<u8, State>,
    sent_at: Instant,
    began: Instant,
    touched: bool,
    touch: Option<bool>,
    spots: Spots,
    area: Rect,
    picture: Rect,
    button: Rect,
    pointed: Option<Instant>,
    // What is going on.
    menu: Option<Menu>,
    /// The menu opened or changed its page: focus goes to its first thing.
    claims: bool,
    saves: Vec<Save>,
    paused: bool,
    speed: f64,
    disc: i32,
    rumbles: Vec<Rumble>,
    /// What was over the game when the window last asked.
    drawn: (bool, bool),
}

/// Why nothing plays it, for someone who has never heard of a core.
fn needs_core(why: &str) -> String {
    format!("{why} A core is the part that runs these games. It doesn't come with WittyPlay: install one (a download), then press Play.")
}

/// Where the console's cores are installed; all consoles when the module didn't say which.
fn core_page(check: &serde_json::Value) -> String {
    let Some(console) = check["console"].as_str().filter(|c| c.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) else {
        return "/page/wittyplay-store".into();
    };
    let name = witty_api::rt::escape(check["consoleName"].as_str().unwrap_or(console)).to_string();
    format!("/page/wittyplay-store-console?item={console}&name={name}")
}

async fn start(app: &App, want: &Want, tell: &Tell, number: u64) -> Result<Ready, Cannot> {
    let game = format!("/games/{}", want.item);
    let cannot = |r: Refused| Cannot { why: r.words, to: String::new() };
    // The module says in words why a game can't be played here, before anything is unpacked.
    let check = call(app, "GET", &format!("{game}/check"), None).await.map_err(cannot)?;
    if check["ready"] == false {
        let why = check["message"].as_str().filter(|w| !w.is_empty()).unwrap_or("WittyPlay doesn't know which console this file is for.");
        if check["reason"] != "core" {
            return Err(Cannot { why: why.into(), to: String::new() });
        }
        return Err(Cannot { why: needs_core(why), to: core_page(&check) });
    }
    loop {
        let now = call(app, "POST", &format!("{game}/prepare"), Some(json!({}))).await.map_err(cannot)?;
        if now["state"] == "ready" {
            break;
        }
        let share = now["done"].as_f64().zip(now["total"].as_f64()).filter(|(_, all)| *all > 0.0).map(|(done, all)| (done / all) as f32);
        tell(number, Step::Preparing(share));
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let settings = format!("/games/settings?item={}", want.item);
    let values = call(app, "GET", &settings, None).await.map(|v| Values::of(&v)).unwrap_or_default();
    let body = json!({"resume": want.resume && want.slot.is_none(), "client": "native", "device": "This computer", "safeMode": want.safe});
    let session = call(app, "POST", &format!("{game}/play"), Some(body)).await.map_err(cannot)?;
    let session: Session = serde_json::from_value(session).map_err(|e| Cannot { why: e.to_string(), to: String::new() })?;
    let address = format!("/consoles/{}/controls?device=desktop&game={}", session.console, want.item);
    let controls = match call(app, "GET", &address, None).await {
        Ok(v) => serde_json::from_value(v).unwrap_or_else(|e| {
            log::warn!("The console's controls can't be read: {e}");
            Controls::default()
        }),
        Err(r) => {
            log::warn!("The console's controls aren't there: {}", r.words);
            Controls::default()
        }
    };
    Ok(Ready { session, controls, values })
}

impl Play {
    /// Opens a game. It gets ready while the window goes on.
    pub fn new(number: u64, want: Want, app: App, work: &Work, waker: Waker) -> Self {
        let now = Instant::now();
        let play = Self {
            number,
            want,
            tell: work.player(),
            app,
            waker,
            stage: Stage::Coming("Getting the game ready…", None),
            session: Session::default(),
            controls: Controls::default(),
            values: Values::default(),
            line: None,
            turn: None,
            newest: Newest::default(),
            frame: None,
            sound: Arc::new(Sound::new(0.06, true)),
            tries: 0,
            aspect: 0.0,
            turns: 0,
            keyboard: Way::default(),
            shortcuts: Shortcuts::default(),
            keys: BTreeSet::new(),
            hot: BTreeMap::new(),
            taps: vec![],
            pads: vec![],
            settling: true,
            fingers: BTreeMap::new(),
            sent: BTreeMap::new(),
            sent_at: now,
            began: now,
            touched: false,
            touch: None,
            spots: Spots::new(),
            area: Rect::default(),
            picture: Rect::default(),
            button: Rect::default(),
            pointed: Some(now),
            menu: None,
            lights: [Rgba::default(); 3],
            claims: false,
            saves: vec![],
            paused: false,
            speed: 1.0,
            disc: 0,
            rumbles: vec![],
            drawn: (false, false),
        };
        play.begin(work);
        play
    }

    fn begin(&self, work: &Work) {
        let (app, want, tell, number) = (self.app.clone(), self.want.clone(), self.tell.clone(), self.number);
        work.go(async move {
            match start(&app, &want, &tell, number).await {
                Ok(ready) => tell(number, Step::Ready(Box::new(ready))),
                Err(cannot) => tell(number, Step::Refused(cannot)),
            }
        });
    }

    /// What it is called, once that is known.
    pub fn title(&self) -> &str {
        &self.session.title
    }

    /// How far it is, for a test that waits.
    #[cfg(test)]
    pub fn state(&self) -> String {
        format!("{:?}, menu {:?}, session {:?}", self.stage, self.menu, self.session.id)
    }

    /// Whether keys, fingers and controllers are the game's.
    pub fn takes_hands(&self) -> bool {
        self.stage == Stage::Playing && self.menu.is_none()
    }

    /// Whether there is nothing but the game to look at.
    pub fn bare(&self) -> bool {
        self.takes_hands() && !self.controls.pad.pointer && !self.controls.pad.aim && self.button_shown().is_none()
    }

    fn button_shown(&self) -> Option<Instant> {
        self.pointed.map(|at| at + POINTED).filter(|until| *until > Instant::now())
    }

    // The game.

    /// Something came of the work.
    pub fn step(&mut self, step: Step, work: &Work) -> Wish {
        match step {
            Step::Preparing(share) => self.stage = Stage::Coming("Unpacking the game…", share),
            Step::Refused(Cannot { why, to }) => {
                self.stage = Stage::Stopped { title: "This game can't start".into(), why, to };
                self.claims = true;
            }
            Step::Ready(ready) => {
                let Ready { session, controls, values } = *ready;
                if self.stage == Stage::Leaving {
                    // It was left while it started.
                    self.session = session;
                    self.end(true, work);
                    return Wish::default();
                }
                (self.aspect, self.turns, self.disc) = (session.aspect, session.turns, session.disc);
                (self.session, self.controls) = (session, controls);
                self.keyboard = Way::keyboard(&self.controls);
                self.shortcuts = Shortcuts::of(&values);
                let hold = match values.words("audio.latency") {
                    "lowest" => 0.03,
                    "smooth" => 0.15,
                    _ => 0.06,
                };
                self.values = values;
                self.sound = Arc::new(Sound::new(hold, false));
                self.loudness();
                self.stage = Stage::Coming("Starting…", None);
                self.join(work);
                self.look_for_saves(work);
                if !self.session.notices.is_empty() {
                    return Wish::say(self.session.notices.join(" "), false);
                }
            }
            Step::Heard(Heard::Picture) => {
                self.frame = self.newest.lock().unwrap_or_else(PoisonError::into_inner).clone();
                if matches!(self.stage, Stage::Coming(..)) {
                    self.stage = Stage::Playing;
                    // Longer at first than after the mouse moved: it is how someone learns where the menu is.
                    (self.tries, self.pointed) = (0, Some(Instant::now() + POINTED));
                    self.sent.clear();
                    if let Some(slot) = self.want.slot.take() {
                        self.act(json!({"type": "load", "slot": slot}), After::Say("Your save is loaded."), work);
                    }
                    self.act(json!({"type": "screens"}), After::Screens, work);
                }
            }
            Step::Heard(Heard::Words(v)) => return self.told(&v),
            Step::Heard(Heard::Lost(why)) => {
                self.line = None;
                self.sound.clear();
                if !matches!(self.stage, Stage::Playing | Stage::Coming(..)) {
                    return Wish::default();
                }
                log::info!("The line to the game is gone: {why}");
                self.tries += 1;
                if self.tries > TRIES {
                    let why = if why.is_empty() { "It ended without saying why.".to_owned() } else { why };
                    self.stage = Stage::Stopped { title: "The game stopped".into(), why, to: String::new() };
                } else {
                    self.stage = Stage::Coming("Getting back to the game…", None);
                    self.join(work);
                }
            }
            Step::Saves(all) => self.saves = all,
            Step::Did(after, how) => return self.did(after, how, work),
            Step::Left => return Wish { close: true, ..Wish::default() },
        }
        Wish::default()
    }

    fn join(&mut self, work: &Work) {
        let (say, said) = tokio::sync::mpsc::unbounded_channel();
        let (turn, turns) = watch::channel(self.quarters());
        (self.line, self.turn) = (Some(say), Some(turn));
        let hello = json!({
            "type": "hello", "v": 2, "app": concat!("WittyPlay ", env!("CARGO_PKG_VERSION")), "device": "wittyplay-app",
            "name": "This computer", "video": ["jpeg"], "audio": ["pcm"], "seats": self.seats(),
            "display": {"hz": 60, "width": 1920, "height": 1080},
        });
        let (tell, number) = (self.tell.clone(), self.number);
        let wait = Duration::from_millis(400) * self.tries;
        let (app, sid, out) = (self.app.clone(), self.session.id.clone(), (self.newest.clone(), self.sound.clone()));
        work.go(async move {
            tokio::time::sleep(wait).await;
            line::join(app, sid, hello.to_string(), said, out, turns, move |heard| tell(number, Step::Heard(heard))).await;
        });
    }

    /// The game says something.
    fn told(&mut self, v: &Value) -> Wish {
        let number = |k: &str| v[k].as_f64().unwrap_or_default();
        match v["type"].as_str().unwrap_or_default() {
            "stream" => {
                if let Some(aspect) = v["aspect"].as_f64() {
                    self.aspect = aspect as f32;
                }
                if let Some(turns) = v["turns"].as_i64() {
                    self.turns = turns as i32;
                }
                if let Some(turn) = &self.turn {
                    turn.send_replace(self.quarters());
                }
            }
            "rumble" => {
                let most = self.values.number("controller.rumble", 1.0).clamp(0.0, 1.0) as f32;
                let strength = (number("strength") / 65535.0).clamp(0.0, 1.0) as f32 * most;
                let motor = usize::from(v["motor"] == "weak");
                for pad in self.pads.iter_mut().filter(|p| f64::from(p.port) == number("port") && p.held.rumbles && !p.way.still) {
                    pad.motors[motor] = strength;
                    let ms = (number("ms") as u32).clamp(20, 5000);
                    self.rumbles.push(Rumble { pad: pad.held.id, strong: pad.motors[0], weak: pad.motors[1], ms });
                }
            }
            "error" => {
                let words = v["text"].as_str().filter(|w| !w.is_empty()).unwrap_or("Something went wrong in the game.");
                return Wish::say(words, true);
            }
            "ended" if self.stage != Stage::Leaving => {
                let words = v["text"].as_str().filter(|w| !w.is_empty());
                self.line = None;
                self.menu = None;
                self.stage = Stage::Stopped {
                    title: "The game ended".into(),
                    why: words.unwrap_or("It stopped by itself.").into(),
                    to: String::new(),
                };
            }
            _ => {}
        }
        Wish::default()
    }

    /// Does something to the game.
    fn act(&self, body: Value, after: After, work: &Work) {
        let (app, tell, number) = (self.app.clone(), self.tell.clone(), self.number);
        let path = format!("/play/{}/action", self.session.id);
        work.go(async move {
            let how = call(&app, "POST", &path, Some(body)).await.map_err(|r| r.words);
            tell(number, Step::Did(after, how));
        });
    }

    fn did(&mut self, after: After, how: Result<Value, String>, work: &Work) -> Wish {
        match (after, how) {
            // Not every core can do this, and nobody asked for it.
            (After::Screens, Err(_)) => {}
            (After::Screens, Ok(v)) => self.session.screens = Some(v["screens"].clone()).filter(Value::is_object),
            (After::Speed, Ok(v)) => self.speed = v["speed"].as_f64().unwrap_or(self.speed),
            (After::Saved, Ok(_)) => {
                self.look_for_saves(work);
                return Wish::say("Saved.", false);
            }
            (After::Say(words), Ok(_)) => return Wish::say(words, false),
            (After::Nothing, Ok(_)) => {}
            (After::Speed, Err(e)) => {
                self.speed = 1.0;
                return Wish::say(e, true);
            }
            (_, Err(e)) => return Wish::say(e, true),
        }
        Wish::default()
    }

    fn look_for_saves(&self, work: &Work) {
        let (app, tell, number) = (self.app.clone(), self.tell.clone(), self.number);
        let path = format!("/games/{}/saves", self.want.item);
        work.go(async move {
            if let Ok(v) = call(&app, "GET", &path, None).await {
                let mut list = if v.is_array() { v } else { v["saves"].clone() };
                if let Some(all) = list.as_array_mut() {
                    all.retain(|s| s["kind"] != "battery"); // earlier in-game saves aren't states to go on from
                }
                tell(number, Step::Saves(serde_json::from_value(list).unwrap_or_default()));
            }
        });
    }

    /// Keeps something in the person's settings.
    fn set(&mut self, key: &str, to: Value, work: &Work) {
        self.values.0.insert(key.into(), to.clone());
        let (app, tell, number) = (self.app.clone(), self.tell.clone(), self.number);
        let body = json!({"level": "person", "settings": {key: to}, "coreOptions": {}});
        work.go(async move {
            if let Err(r) = call(&app, "PUT", "/games/settings", Some(body)).await {
                tell(number, Step::Did(After::Nothing, Err(r.words)));
            }
        });
    }

    fn loudness(&self) {
        let mute = self.values.on("audio.mute", false);
        self.sound.volume(if mute { 0.0 } else { self.values.number("audio.volume", 1.0) as f32 });
    }

    fn end(&mut self, save: bool, work: &Work) {
        self.stage = Stage::Leaving;
        (self.line, self.menu) = (None, None);
        self.sound.clear();
        let (app, tell, number, sid) = (self.app.clone(), self.tell.clone(), self.number, self.session.id.clone());
        work.go(async move {
            stop(&app, &sid, save).await;
            tell(number, Step::Left);
        });
    }

    /// Ends the game, saved or not. One that hasn't started yet ends as soon as it has.
    fn leave(&mut self, save: bool, work: &Work) -> Wish {
        if self.session.id.is_empty() {
            self.stage = Stage::Leaving;
            return Wish { close: true, ..Wish::default() };
        }
        self.end(save, work);
        Wish::default()
    }

    /// The game's session, for the app that closes while it runs.
    pub fn session(&self) -> Option<String> {
        (!self.session.id.is_empty()).then(|| self.session.id.clone())
    }

    // The picture.

    /// Quarters with the clock from the picture as the console made it to how it is seen.
    fn quarters(&self) -> i32 {
        let own = self.values.words("display.rotate").parse::<i32>().unwrap_or_default() / 90;
        (own - self.turns).rem_euclid(4)
    }

    /// Where the picture goes in this place.
    fn place(&self, area: Rect, scale: f32) -> Rect {
        let Some(f) = &self.frame else { return area };
        let (w, h) = (f.width as f32, f.height as f32);
        let game = if self.aspect > 0.0 { if self.quarters() % 2 == 0 { self.aspect } else { 1.0 / self.aspect } } else { w / h };
        let shape = match self.values.words("display.aspect") {
            "stretch" => return area,
            "4:3" => 4.0 / 3.0,
            "16:9" => 16.0 / 9.0,
            "square" => w / h,
            "custom" => self.values.number("display.aspectCustom", 1.33).clamp(0.2, 5.0) as f32,
            _ => game,
        };
        let (mut out_w, mut out_h) = if area.w / area.h > shape { (area.h * shape, area.h) } else { (area.w, area.w / shape) };
        if self.values.on("display.integer", false) {
            let whole = (out_h * scale / h).floor().max(1.0) * h / scale;
            if whole <= area.h {
                (out_w, out_h) = (whole * shape, whole);
            }
        }
        // On a tall window with buttons for fingers, it stands above them.
        let free = area.h - out_h;
        let above = if self.touch_shown() && area.h > area.w { (free / 2.0).min(MENU_ROOM) } else { free / 2.0 };
        Rect::new(area.x + (area.w - out_w) / 2.0, area.y + above, out_w, out_h)
    }

    /// The newest picture, for the window to draw.
    pub fn video(&self, scale: f32) -> Option<Video<'_>> {
        let f = self.frame.as_deref()?;
        let part = |k: &str| self.values.number(k, 0.0).clamp(0.0, 1.0) as f32;
        let usual = |k: &str| self.values.number(k, 1.0).clamp(0.0, 4.0) as f32;
        let crop = |k: &str| (self.values.number(k, 0.0) / 100.0).clamp(0.0, 0.4) as f32;
        let effects = Effects {
            out: [(self.picture.w * scale).round().max(1.0) as u32, (self.picture.h * scale).round().max(1.0) as u32],
            crop: [crop("display.cropX"), crop("display.cropY")],
            sample: match self.values.words("display.scaling") {
                "pixel" => 0,
                "smooth" => 2,
                _ => 1,
            },
            curve: part("display.curve"),
            glow: part("display.glow"),
            scanlines: part("display.scanlines"),
            grid: part("display.lcdGrid"),
            mask: part("display.mask"),
            vignette: part("display.vignette"),
            contrast: usual("display.contrast"),
            brightness: usual("display.brightness"),
            saturation: usual("display.saturation"),
            gamma: usual("display.gamma"),
        };
        Some(Video {
            width: f.width,
            height: f.height,
            pixels: Pixels::Rgba(&f.pixels),
            hdr: None,
            full_range: true,
            matrix: witty_paint::Matrix::Bt709,
            serial: f.serial,
            // The scene has it at its own place and shape already.
            placement: Placement { fit: Fit::Stretch, effects: Some(effects), ..Placement::default() },
            subtitles: &[],
        })
    }

    // Hands.

    fn ms(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    /// The players this app is.
    fn seats(&self) -> Vec<u8> {
        let mut all: BTreeSet<u8> = self.pads.iter().map(|p| p.port).collect();
        all.insert(0);
        all.into_iter().collect()
    }

    fn say(&self, what: Say) {
        if let Some(line) = &self.line {
            // A line that is gone says so itself.
            let _ = line.send(what);
        }
    }

    /// Sends what is held, for every player it changed for, or for all when it is time.
    fn send(&mut self, work: &Work) -> Wish {
        let (ms, now) = (self.ms(), Instant::now());
        self.taps.retain(|(_, until)| *until > now);
        let down: Vec<&str> = self.keys.iter().map(String::as_str).chain(self.taps.iter().map(|(code, _)| *code)).collect();
        let mut ports: BTreeMap<u8, State> = self.seats().into_iter().map(|p| (p, State::default())).collect();
        let fingers = self.fingers.values().map(|(hold, x, y)| (*hold, (*x, *y)));
        let own = self.keyboard.read_keys(down.into_iter(), ms).and(touch::state(&self.controls, &self.spots, self.area, fingers));
        ports.insert(0, own);
        if !self.settling {
            for pad in &mut self.pads {
                let state = ports.entry(pad.port).or_default();
                *state = state.and(pad.way.read(&pad.held, ms));
            }
        }
        let mut did = vec![];
        for (port, state) in &mut ports {
            state.buttons = self.shortcuts.take(*port, state.buttons, &mut did);
        }
        let all = now.duration_since(self.sent_at) >= AGAIN;
        for (port, state) in ports {
            if all || self.sent.get(&port) != Some(&state) {
                self.say(Say::Hands(state.bytes(port)));
                self.sent.insert(port, state);
            }
        }
        if all {
            self.sent_at = now;
        }
        let mut wish = Wish::default();
        for (hot, on) in did {
            let more = self.shortcut(hot, on, work);
            wish.say = more.say.or(wish.say);
        }
        wish
    }

    /// Nothing is held any more: a menu opens, or the window went out of sight.
    pub fn let_go(&mut self) {
        self.keys.clear();
        self.hot.clear();
        self.taps.clear();
        self.fingers.clear();
        self.settling = true;
        for port in self.seats() {
            self.say(Say::Hands(State::default().bytes(port)));
            self.sent.insert(port, State::default());
        }
        for pad in self.pads.iter_mut().filter(|p| p.motors != [0.0; 2]) {
            pad.motors = [0.0; 2];
            self.rumbles.push(Rumble { pad: pad.held.id, strong: 0.0, weak: 0.0, ms: 1 });
        }
    }

    /// Something was pressed, moved or let go while it plays. `None`: it isn't the game's.
    pub fn input(&mut self, input: Input, work: &Work) -> Option<Wish> {
        if !self.takes_hands() {
            return None;
        }
        match input {
            Input::Key { code, down } => {
                if self.keyboard.has(&code) {
                    if down {
                        self.keys.insert(code)
                    } else {
                        self.keys.remove(&code)
                    };
                } else if down {
                    let hot = self.shortcuts.key(&code)?;
                    self.hot.insert(code, hot);
                    return Some(self.shortcut(hot, true, work));
                } else {
                    let hot = self.hot.remove(&code)?;
                    return Some(if hot.lasts() { self.shortcut(hot, false, work) } else { Wish::default() });
                }
            }
            Input::Tap { code } => {
                if !self.keyboard.has(code) {
                    return None;
                }
                self.taps.push((code, Instant::now() + Duration::from_millis(120)));
            }
            Input::Finger { id, x, y, phase } => return self.finger(id, (x, y), phase, work),
            Input::Pads(held) => {
                if self.take_pads(held) {
                    self.open_menu(work);
                    return Some(Wish::default());
                }
            }
            Input::Power(..) => return Some(Wish::default()),
        }
        Some(self.send(work))
    }

    /// The controllers there are. `true`: one of them asks for the menu.
    fn take_pads(&mut self, held: Vec<Held>) -> bool {
        self.settling &= held.iter().any(Held::busy);
        let asks = !self.settling && held.iter().any(hands::menu);
        let before = self.seats();
        for gone in self.pads.extract_if(.., |p| held.iter().all(|h| h.id != p.held.id)) {
            log::info!("{} is gone", gone.held.name);
        }
        for h in held {
            if let Some(pad) = self.pads.iter_mut().find(|p| p.held.id == h.id) {
                pad.held = h;
            } else if self.pads.is_empty() || h.busy() {
                // Another one is a player once something on it is pressed: some lie around.
                let Some(port) = (0..8).find(|port| self.pads.iter().all(|p| p.port != *port)) else { continue };
                let way = Way::controller(&self.controls, &h);
                self.pads.push(Pad { held: h, port, way, motors: [0.0; 2] });
            }
        }
        let seats = self.seats();
        if seats != before {
            self.say(Say::Words(json!({"type": "seats", "ports": seats, "take": false}).to_string()));
        }
        asks
    }

    fn finger(&mut self, id: u64, at: (f32, f32), phase: Phase, work: &Work) -> Option<Wish> {
        let quarters = self.quarters();
        if id != MOUSE && !self.touched {
            self.touched = true;
            self.waker.wake();
        }
        match phase {
            Phase::Down => {
                if self.menu_button() && self.button.contains(at.0, at.1) {
                    self.open_menu(work);
                    return Some(Wish::default());
                }
                self.pointed = Some(Instant::now());
                let none = Spots::new();
                let spots = if self.touch_shown() { &self.spots } else { &none };
                let hold = touch::hold(&self.controls, spots, self.area, self.picture, at);
                let Some(hold) = hold else {
                    // The first touch shows the menu button, where there was nothing.
                    self.waker.wake();
                    return Some(Wish::default());
                };
                self.fingers.insert(id, (hold, at.0, at.1));
                if hold == Hold::Screen {
                    self.say(Say::Hands(hands::pointer(true, touch::on_picture(self.picture, at, quarters))));
                    return Some(Wish::default());
                }
            }
            Phase::Moved => {
                let finger = self.fingers.get_mut(&id)?;
                (finger.1, finger.2) = at;
                if finger.0 == Hold::Screen {
                    self.say(Say::Hands(hands::pointer(true, touch::on_picture(self.picture, at, quarters))));
                    return Some(Wish::default());
                }
            }
            Phase::Up => {
                let (hold, ..) = self.fingers.remove(&id)?;
                if hold == Hold::Screen {
                    let off = hands::pointer(false, touch::on_picture(self.picture, at, quarters));
                    for _ in 0..3 {
                        self.say(Say::Hands(off.clone()));
                    }
                    return Some(Wish::default());
                }
            }
        }
        Some(self.send(work))
    }

    /// The mouse moved over the window.
    pub fn pointing(&mut self) {
        if self.takes_hands() {
            let shown = self.button_shown().is_some();
            self.pointed = Some(Instant::now());
            if !shown {
                self.waker.wake();
            }
        }
    }

    fn touch_shown(&self) -> bool {
        self.touch.unwrap_or(self.touched && self.pads.is_empty())
    }

    fn menu_button(&self) -> bool {
        self.touch_shown() || self.button_shown().is_some()
    }

    fn fastest(&self) -> f64 {
        let most = if self.session.max_speed > 1.0 { self.session.max_speed } else { f64::INFINITY };
        self.values.number("emulation.ffSpeed", 4.0).min(most)
    }

    fn run_at(&mut self, speed: f64, work: &Work) {
        if self.speed != speed {
            self.speed = speed;
            self.act(json!({"type": "speed", "value": speed}), After::Speed, work);
        }
    }

    fn quick_slot(&self) -> i64 {
        Some(self.values.number("states.quickSlot", 1.0) as i64).filter(|s| wire::SLOTS.contains(s)).unwrap_or(1)
    }

    fn shortcut(&mut self, hot: Hot, on: bool, work: &Work) -> Wish {
        match hot {
            Hot::FastForward if self.values.words("emulation.ffMode") == "toggle" => {
                if on {
                    let to = if self.speed > 1.0 { 1.0 } else { self.fastest() };
                    self.run_at(to, work);
                }
            }
            Hot::FastForward => self.run_at(if on { self.fastest() } else { 1.0 }, work),
            Hot::Slow => self.run_at(if on { self.values.number("emulation.slowSpeed", 0.5) } else { 1.0 }, work),
            Hot::Rewind => self.act(json!({"type": "rewind", "on": on}), After::Nothing, work),
            _ if !on => {}
            Hot::QuickSave => self.act(json!({"type": "save", "slot": self.quick_slot()}), After::Saved, work),
            Hot::QuickLoad => self.act(json!({"type": "load", "slot": self.quick_slot()}), After::Say("Loaded."), work),
            Hot::Pause => {
                self.paused = !self.paused;
                self.act(json!({"type": "pause", "on": self.paused}), After::Nothing, work);
                return Wish::say(if self.paused { "Paused." } else { "Going on." }, false);
            }
            Hot::Advance => {
                if self.paused {
                    self.act(json!({"type": "advance", "value": 1}), After::Nothing, work);
                }
            }
            Hot::Screenshot => self.keep_picture(work),
            Hot::Menu => self.open_menu(work),
            Hot::Mute => return self.mute(work),
        }
        Wish::default()
    }

    fn mute(&mut self, work: &Work) -> Wish {
        let mute = !self.values.on("audio.mute", false);
        self.set("audio.mute", mute.into(), work);
        self.loudness();
        Wish::say(if mute { "The sound is off." } else { "The sound is on." }, false)
    }

    fn keep_picture(&self, work: &Work) {
        let (app, tell, number) = (self.app.clone(), self.tell.clone(), self.number);
        let path = format!("/play/{}/screenshot", self.session.id);
        work.go(async move {
            let how = call(&app, "POST", &path, Some(json!({}))).await.map_err(|r| r.words);
            tell(number, Step::Did(After::Say("The picture is kept with the game."), how));
        });
    }

    // Time.

    /// The time came that [`Self::alarm`] said.
    pub fn wake(&mut self, work: &Work) -> Wish {
        let mut wish = Wish::default();
        if self.takes_hands() {
            let turbo = self.keyboard.repeats() || self.pads.iter().any(|p| p.way.repeats());
            if turbo || !self.taps.is_empty() || self.sent_at.elapsed() >= AGAIN {
                wish = self.send(work);
            }
        }
        if self.pointed.is_some() && self.button_shown().is_none() {
            self.pointed = None;
        }
        wish.rumbles = std::mem::take(&mut self.rumbles);
        wish
    }

    /// Whether something that is drawn over the game is another since the last time.
    pub fn wants_scene(&mut self) -> bool {
        let now = (self.menu_button(), self.touch_shown());
        std::mem::replace(&mut self.drawn, now) != now
    }

    /// When something is due by itself.
    pub fn alarm(&self) -> Option<Instant> {
        if !self.takes_hands() {
            return None;
        }
        let turbo = self.keyboard.repeats() || self.pads.iter().any(|p| p.way.repeats()) || !self.taps.is_empty();
        let hands = if turbo { Instant::now() + Duration::from_millis(16) } else { self.sent_at + AGAIN };
        self.button_shown().into_iter().chain([hands]).min()
    }

    /// Back, or Escape. Always the player's.
    pub fn back(&mut self, work: &Work) -> Wish {
        match (&self.stage, &self.menu) {
            (Stage::Playing, None) => self.open_menu(work),
            (Stage::Playing, Some(Menu::Main)) => self.close_menu(work),
            (Stage::Playing, Some(_)) => self.turn_to(Menu::Main),
            (Stage::Leaving, _) => {}
            _ => return self.leave(true, work),
        }
        Wish::default()
    }

    // Drawing.

    /// The game, and what is over it.
    pub fn scene(&mut self, v: &Viewport, theme: &Theme, before: Option<&Scene>, text: &mut dyn TextMeasure) -> Scene {
        let title = if self.session.title.is_empty() { "WittyPlay" } else { &self.session.title };
        let mut scene = Scene::new(title, v.size, theme);
        scene.background = Rgba([0, 0, 0, 255]);
        self.area =
            Rect::new(v.insets.left, v.insets.top, v.size.0 - v.insets.left - v.insets.right, v.size.1 - v.insets.top - v.insets.bottom);
        self.picture = self.place(self.area, v.scale);
        if self.frame.is_some() {
            scene.push("game", self.picture, None, Paint::Video).access = Some(Access::new(Role::Image, title));
        }
        let size = parts::letters(v);
        let mut d = Draw::new(&mut scene, text, theme, size, v.tv);
        match self.stage.clone() {
            Stage::Playing if self.menu.is_some() => self.menu_scene(&mut d, v, before),
            Stage::Playing => {
                let portrait = self.area.h > self.area.w;
                let kind = if self.area.w.min(self.area.h) < 600.0 { "phone" } else { "tablet" };
                let shape = format!("{kind}-{}", if portrait { "portrait" } else { "landscape" });
                self.spots = touch::spots(&self.controls, portrait, &shape);
                if self.touch_shown() {
                    self.pad_scene(&mut d);
                }
                if self.menu_button() {
                    // Someone with keys or a controller is told how to open it: the button is for a pointer.
                    let how = (!self.touch_shown()).then_some("Esc, or Start + Select");
                    let (w, h) = if how.is_some() { (size * 13.0, size * 3.4) } else { (size * 5.0, size * 2.4) };
                    self.button = Rect::new(self.area.x + (self.area.w - w) / 2.0, self.area.y + size * 0.6, w, h);
                    let paint = Paint::Box { fill: Fill::Solid(Rgba([0, 0, 0, 170])), radius: h / 2.0, border: Some((1.0, WHITE)) };
                    d.push("menu", self.button, paint).access = Some(Access::new(Role::Button, "Menu"));
                    if let Some(how) = how {
                        let under = Rect::new(self.button.x, self.button.y + size * 1.85, w, size * 1.2);
                        let style = TextStyle::new(size * 0.75, WHITE).centered();
                        d.push("menu/how", under, Paint::Text { text: how.into(), style });
                    }
                    let words = Rect::new(self.button.x, self.button.y + size * 0.45, w, size * 1.4);
                    let style = TextStyle::new(size * 0.9, WHITE).bold().centered();
                    d.push("menu/words", words, Paint::Text { text: "Menu".into(), style });
                }
            }
            stage => self.stage_scene(&mut d, v, &stage),
        }
        if std::mem::take(&mut self.claims) {
            scene.claim = scene.default_focus;
        }
        scene
    }

    /// The game comes, goes or can't: words in the middle, and what can be done.
    fn stage_scene(&self, d: &mut Draw<'_>, v: &Viewport, stage: &Stage) {
        let s = d.size;
        let veil = Paint::Box { fill: Fill::Solid(d.theme.background), radius: 0.0, border: None };
        d.push("ground", Rect::new(0.0, 0.0, v.size.0, v.size.1), veil);
        let from = d.scene.nodes.len();
        let w = (self.area.w - s * 2.5).min(s * 34.0);
        let x = self.area.x + (self.area.w - w) / 2.0;
        let name = if self.session.title.is_empty() { "Your game" } else { &self.session.title };
        let mut all = vec![];
        let y = match stage {
            Stage::Coming(words, share) => {
                let mut y = d.heading(name, words, (x, 0.0, w));
                if let Some(share) = share {
                    d.progress(*share, Rect::new(x, y, w, s * 0.5));
                    y += s * 1.5;
                }
                all.push(Press::new("leave", "Cancel"));
                y
            }
            Stage::Stopped { title, why, to } => {
                let y = d.heading(title, why, (x, 0.0, w));
                if to.is_empty() {
                    all.push(Press::new("again", "Try again").kind(Kind::Main));
                    all.push(Press::new("safe", "Try with usual settings").note("No cheats, no patches, and none of your changes"));
                } else {
                    all.push(Press::new("helps", "Choose what to install").kind(Kind::Main));
                }
                all.push(Press::new("leave", "Back"));
                y
            }
            _ => d.heading(name, "Saving where you are…", (x, 0.0, w)),
        };
        let first = all.first().map(|p| parts::id(&p.part));
        let end = d.buttons(&all, false, (x, y, w));
        parts::lower(d.scene, from, self.area.y + ((self.area.h - end) / 2.0).max(s));
        d.scene.default_focus = first;
    }

    /// The pad for fingers.
    fn pad_scene(&self, d: &mut Draw<'_>) {
        let fingers = self.fingers.values().map(|(hold, x, y)| (*hold, (*x, *y)));
        let pressed = touch::state(&self.controls, &self.spots, self.area, fingers);
        for (control, spot) in touch::shown(&self.controls, &self.spots) {
            let r = touch::place(control, spot, self.area);
            let strength = spot.opacity.unwrap_or(0.6).clamp(0.1, 1.0);
            let ink = |by: f32| Rgba([255, 255, 255, (255.0 * strength * by) as u8]);
            let part = format!("touch/{}", control.key);
            let round = r.h / 2.0;
            let line = Some(((r.h * 0.025).max(1.5), ink(0.9)));
            if control.kind == "dpad" && !control.steers() {
                let arm = r.w / 3.0;
                let arms = [
                    (4, Rect::new(r.x + arm, r.y, arm, arm)),
                    (5, Rect::new(r.x + arm, r.y + arm * 2.0, arm, arm)),
                    (6, Rect::new(r.x, r.y + arm, arm, arm)),
                    (7, Rect::new(r.x + arm * 2.0, r.y + arm, arm, arm)),
                ];
                for (bit, rect) in arms {
                    let by = if pressed.buttons >> bit & 1 == 1 { 0.8 } else { 0.25 };
                    d.push(&format!("{part}/{bit}"), rect, Paint::Box { fill: Fill::Solid(ink(by)), radius: arm * 0.2, border: line });
                }
                continue;
            }
            let down = !control.steers() && (0..16).contains(&control.id) && pressed.buttons >> control.id & 1 == 1;
            let paint = Paint::Box { fill: Fill::Solid(ink(if down { 0.8 } else { 0.25 })), radius: round, border: line };
            d.push(&part, r, paint);
            if control.steers() {
                let (dx, dy) = (f32::from(pressed.sticks[0]) / 32767.0, f32::from(pressed.sticks[1]) / 32767.0);
                let knob = r.w * 0.45;
                let at = Rect::new(r.x + (r.w - knob) / 2.0 + dx * r.w * 0.28, r.y + (r.h - knob) / 2.0 + dy * r.h * 0.28, knob, knob);
                d.push(&format!("{part}/knob"), at, Paint::Box { fill: Fill::Solid(ink(0.7)), radius: knob / 2.0, border: None });
                continue;
            }
            let letters = (r.h * 0.4).min(r.w / control.label.chars().count().max(1) as f32 * 1.3).max(8.0);
            let style = TextStyle::new(letters, if down { Rgba([0, 0, 0, 255]) } else { ink(1.0) }).bold().centered();
            let high = d.text.measure(&control.label, &style, r.w).height;
            let place = Rect::new(r.x, r.y + (r.h - high) / 2.0, r.w, high);
            d.push(&format!("{part}/label"), place, Paint::Text { text: control.label.clone(), style });
        }
    }
}

/// What the button that opens the menu needs above the picture on a tall window.
const MENU_ROOM: f32 = 56.0;
const WHITE: Rgba = Rgba([255, 255, 255, 255]);

/// Ends a game's session. Nobody waits for one that is gone already.
pub async fn stop(app: &App, sid: &str, save: bool) {
    let address = if save { format!("/play/{sid}") } else { format!("/play/{sid}?save=false") };
    if let Err(r) = call(app, "DELETE", &address, None).await {
        log::warn!("The game couldn't be ended: {}", r.words);
    }
}
