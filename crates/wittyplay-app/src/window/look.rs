// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Drives the whole app with no window and draws its screens to pictures, for someone to look at. It takes the
//! module's folder, and plays the module's built-in test core, so it runs only when asked:
//!
//! ```bash
//! WITTYPLAY_LOOK="<module>|<pictures>" cargo test --features testcore -- --ignored screens
//! ```
//!
//! It opens no window, makes no sound and reaches no server. It also looks whether a deleted or unsaved game does
//! what the app says.

use super::*;
use std::thread::sleep;
use witty_scene::{Action, Paint};
use witty_shell::{Phase, Waker};

const SIZES: [(&str, f32, f32, bool); 6] = [
    ("small", 360.0, 480.0, false),
    ("phone", 390.0, 844.0, false),
    ("tablet", 834.0, 1194.0, false),
    ("computer", 1280.0, 800.0, false),
    ("wide", 1440.0, 900.0, false),
    ("tv", 1920.0, 1080.0, true),
];

struct Seen {
    app: Window,
    text: Text,
    out: PathBuf,
}

fn viewport(size: (f32, f32), tv: bool) -> Viewport {
    Viewport { size, scale: 1.0, insets: Default::default(), tv, comfort: Default::default() }
}

impl Seen {
    fn pump(&mut self, times: usize) {
        for _ in 0..times {
            sleep(Duration::from_millis(30));
            self.app.wake(&mut Ask::default());
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Window) -> bool) {
        for _ in 0..1000 {
            if done(&self.app) {
                return;
            }
            self.pump(1);
        }
        let said = self.app.toast.as_ref().map(|(words, ..)| words.clone());
        let trail: Vec<_> = self.app.trail.iter().map(|e| (&e.route, e.place.is_some(), &e.problem)).collect();
        let play = self.app.play.as_ref().map(Play::state);
        panic!("never: {what}. It said {said:?}, {:?}, {trail:?}, {play:?}", self.app.problem);
    }

    /// The screen as it is at one size, with its pictures read.
    fn scene(&mut self, size: (f32, f32), tv: bool) -> Scene {
        let v = viewport(size, tv);
        let mut before = None;
        for _ in 0..6 {
            let scene = self.app.scene(&v, before.as_ref(), &mut self.text);
            let wanted: Vec<(String, u32, u32)> = scene
                .nodes
                .iter()
                .filter_map(|n| match &n.paint {
                    Paint::Image { url, .. } => Some((url.clone(), n.rect.w.max(1.0) as u32, n.rect.h.max(1.0) as u32)),
                    _ => None,
                })
                .collect();
            for (url, w, h) in wanted {
                self.app.showing(&url, w, h);
            }
            before = Some(scene);
            self.pump(5);
        }
        self.app.scene(&v, before.as_ref(), &mut self.text)
    }

    fn picture(&mut self, name: &str, sizes: &[&str]) {
        for (size, w, h, tv) in SIZES.into_iter().filter(|(n, ..)| sizes.is_empty() || sizes.contains(n)) {
            let scene = self.scene((w, h), tv);
            let marks = witty_paint::Marks { focused: scene.default_focus, ..Default::default() };
            let (pictures, video) = self.app.sources();
            let drawn = witty_paint::render(&scene, 1.0, marks, &mut self.text, pictures, video, &Default::default());
            let bytes: Vec<u8> = drawn.data().iter().flat_map(|p| [p.r, p.g, p.b, p.a]).collect();
            let picture = image::RgbaImage::from_raw(drawn.width().into(), drawn.height().into(), bytes).expect("its own size");
            picture.save(self.out.join(format!("{name}-{size}.png"))).expect("the picture is kept");
        }
    }

    /// Puts one of the shared looks on.
    fn dress(&mut self, theme: &str) {
        self.app.look = theme.into();
        self.scene((390.0, 844.0), false);
        let theme = screens::Theme::named(theme).expect("a shared look");
        (self.app.colours, self.app.theme) = (app_theme(&theme), Arc::new(theme));
    }

    fn go(&mut self, to: &str) {
        self.app.go(to, false, &mut Ask::default());
        self.pump(15);
    }

    fn press(&mut self, part: &str) {
        self.app.act(Action::Control { node: parts::OWN.into(), part: part.into() }, &mut Ask::default());
        self.pump(8);
    }

    fn plays(&mut self) {
        self.until("the game plays", |a| a.play.as_ref().is_some_and(Play::takes_hands));
        self.pump(20);
    }

    fn input(&mut self, input: Input) -> bool {
        self.app.played(input, &mut Ask::default())
    }
}

#[test]
#[ignore = "needs the module's folder"]
fn screens() {
    let given = std::env::var("WITTYPLAY_LOOK").expect("WITTYPLAY_LOOK=<module>|<pictures>");
    let [module, out]: [&str; 2] = given.split('|').collect::<Vec<_>>().try_into().expect("two folders");
    let work = std::env::temp_dir().join(format!("wittyplay-look-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let (data, shelf) = (work.join("data"), work.join("Games"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&shelf).unwrap();
    std::fs::create_dir_all(out).unwrap();
    for name in ["Paper Kites", "Night Garden", "The Long Way Round the Very Tall Mountain", "Tin Boat"] {
        std::fs::write(shelf.join(format!("{name}.wittytest")), name).unwrap();
    }
    let alone = work.join("Alone.wittytest");
    std::fs::write(&alone, "alone").unwrap();

    crate::logs::keep(&PathBuf::from(out));
    let app = Window::new(PathBuf::from(module), data.clone(), Waker::new(|| {}));
    let mut s = Seen { app, text: Text::default(), out: out.into() };
    s.picture("starting", &["computer"]);
    s.until("the app starts", |a| a.core.is_some() && !a.trail.is_empty());
    s.pump(20);
    s.picture("first", &[]);

    // A file is played with no folder and no scan.
    s.app.event(Event::FilesOpened(vec![alone]), &mut Ask::default());
    s.plays();
    s.picture("alone", &["computer"]);
    s.press("quit");
    s.until("the game is over", |a| a.play.is_none());

    s.app.event(Event::FilesDropped(vec![shelf.clone()]), &mut Ask::default());
    s.until("the folder is there", |a| a.home.folders.len() == 1);
    s.pump(120);
    let library = s.app.home.folders[0].route.clone();
    s.go(&library);
    s.until("the library is there", |a| a.trail.last().is_some_and(|e| e.place.is_some()));
    s.pump(20);
    s.picture("library", &[]);
    s.go("/settings");
    s.picture("settings", &["phone", "computer"]);
    // Every entry of the menu opens something.
    let menu = s.app.trail.last().and_then(|e| e.place.as_ref()).map(|p| p.menu().items).unwrap_or_default();
    for (n, entry) in menu.into_iter().filter(|e| !e.route.is_empty()).enumerate() {
        s.app.toast = None;
        s.go(&entry.route);
        s.pump(20);
        s.picture(&format!("menu-entry-{n}"), &["computer"]);
        println!("{} ({}): {:?}", entry.label, entry.route, s.app.toast.as_ref().map(|t| &t.0));
    }
    s.go("/");
    s.pump(20);
    s.picture("start", &[]);

    // The same pages in the shared looks, one of them with corners and fonts of its own.
    let kept = s.app.look.clone();
    for look in ["default", "light", "paper"] {
        s.dress(look);
        for (name, route) in [("games", "/page/wittyplay-couch"), ("library", &*library), ("module-settings", "/page/wittyplay-settings")]
        {
            s.go(route);
            s.pump(20);
            s.picture(&format!("{look}-{name}"), &["phone", "wide"]);
        }
    }
    s.app.look = kept;

    let game = s.app.home.recent.first().expect("the game that was played").id.clone();
    s.go(&format!("/item/{game}"));
    s.picture("game", &[]);
    s.go(&format!("/play/{game}"));
    s.plays();
    s.picture("playing", &["phone", "computer", "tv"]);
    assert!(s.input(Input::Key { code: "ArrowRight".into(), down: true }), "the arrows are the game's");
    s.pump(10);
    s.input(Input::Key { code: "ArrowRight".into(), down: false });
    s.input(Input::Finger { id: 7, x: 200.0, y: 300.0, phase: Phase::Down });
    s.input(Input::Finger { id: 7, x: 200.0, y: 300.0, phase: Phase::Up });
    s.picture("fingers", &["phone", "tablet", "computer"]);
    assert!(s.app.back(&mut Ask::default()), "back opens the menu");
    s.picture("menu", &[]);
    s.press("save");
    s.picture("menu-save", &["computer"]);
    s.press("into/1");
    s.pump(40);
    s.app.back(&mut Ask::default());
    s.press("load");
    s.picture("menu-load", &["phone", "computer"]);
    s.press("menu/main");
    s.press("throw");
    s.picture("menu-sure", &["small", "computer"]);
    s.press("sure");
    s.until("the game is over", |a| a.play.is_none());
    s.app.closing(&Geometry { size: (1280.0, 800.0), position: None, fullscreen: false });
    drop(std::fs::remove_dir_all(work));
}

/// "Play something now" with the games and the core a package has: a game starts and draws, and they can be removed
/// again without the offer coming back.
#[test]
#[ignore = "needs a packaged module with the starter core"]
fn starter_games() {
    let module = std::env::var("WITTYPLAY_STARTER_MODULE").expect("the module folder of a packaging/build.sh build");
    let work = std::env::temp_dir().join(format!("wittyplay-starter-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let data = work.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let app = Window::new(PathBuf::from(module), data.clone(), Waker::new(|| {}));
    let mut s = Seen { app, text: Text::default(), out: work.clone() };
    s.until("the offer is there", |a| a.home.starter == crate::starter::Starter::Offered);
    // The package's core is ready before anything is pressed, and stays when the games go.
    let ready = |s: &Seen| {
        let core = s.app.core.clone().unwrap();
        let ask = crate::work::call(&core, "GET", "/games/consoles", None);
        let list = tokio::runtime::Runtime::new().unwrap().block_on(ask).unwrap();
        let gb = list.as_array().unwrap().iter().find(|c| c["id"] == "gb").unwrap();
        assert_eq!(gb["playsOn"], "gambatte", "{gb}");
    };
    ready(&s);
    s.press("starter");
    s.plays();
    assert!(s.app.play.as_ref().is_some_and(|p| p.title().contains("Libbet")), "{:?}", s.app.play.as_ref().map(Play::title));
    s.press("quit");
    s.until("the game is over", |a| a.play.is_none());
    s.go("/");
    s.until("they are here", |a| a.home.starter == crate::starter::Starter::Added);
    s.press("starter-remove");
    s.until("they are gone", |a| a.home.starter == crate::starter::Starter::No && a.home.folders.is_empty());
    assert!(!crate::starter::folder(&data).exists());
    ready(&s);
    drop(std::fs::remove_dir_all(work));
}
