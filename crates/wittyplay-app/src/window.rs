// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The window: which place of the app shows, the menu around it, and an open game over it all. The module's pages are
//! drawn by the SDK's shared renderer, as in every Witty app.

use crate::{
    artwork::Artwork,
    kept::{Kept, Place as Was},
    parts,
    play::{self, Play, Want, Wish},
    start::{self, Folder, Home},
    starter,
    work::{Done, Work, said},
    world::{self, World},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use witty_app::{App as Core, Event as Happened, Look, Note, Place};
use witty_page::{Chrome, Deed, Outcome, Page, Space, app_theme, framed};
use witty_paint::{Pictures, Text, Video};
use witty_scene::{Action, Direction, Fill, NodeId, Paint, Rect, Rgba, Scene, Theme};
use witty_screens::{
    Action as Does, Document, Node, PropsExt, ServerName, Shell, catalogue, profile_for, scene as screens, shell_for, themes,
};
use witty_shell::{App, Ask, Event, Geometry, Input, Key, NamedKey, Viewport, Waker};

/// How long something said stays.
const SAID: Duration = Duration::from_secs(5);
/// The most places Back goes through.
const DEEPEST: usize = 40;

#[cfg(test)]
mod look;

/// A place someone went to.
struct Entry {
    id: u64,
    route: String,
    place: Option<Place>,
    page: Option<Box<Page>>,
    /// The window it was asked for. Another one: it is asked for again.
    fits: Option<(f32, f32)>,
    /// The page has to be drawn from its document again.
    stale: bool,
    /// Something in the app changed since the module was asked for it.
    old: bool,
    more: Vec<String>,
    asked: HashSet<String>,
    problem: Option<String>,
}

/// The app's window.
pub struct Window {
    work: Option<Work>,
    core: Option<Core>,
    data: PathBuf,
    /// The module's folder, which has the starter games.
    module: PathBuf,
    waker: Waker,
    /// The app can't go on: why.
    problem: Option<String>,
    home: Home,
    trail: Vec<Entry>,
    /// The games world, in a web view over the window.
    world: World,
    /// False once this computer can't show it: the app's own screens stay.
    world_works: bool,
    /// The colours the app's own screens share with the world.
    wears: world::Look,
    count: u64,
    play: Option<Play>,
    /// Where to go when the open game has ended.
    next: Option<String>,
    chrome: Option<Chrome>,
    framed: Option<(String, (f32, f32))>,
    look: String,
    theme: Arc<screens::Theme>,
    colours: Theme,
    worn: Option<(String, bool)>,
    dressed: Option<screens::Colour>,
    toast: Option<(String, bool, Instant)>,
    over: bool,
    art: Artwork,
    viewport: Option<Viewport>,
    waiting: Vec<PathBuf>,
    locale: String,
    fullscreen: bool,
}

fn space(v: &Viewport) -> Space {
    Space {
        size: v.size,
        insets: v.insets,
        text_scale: v.comfort.text_scale,
        right_to_left: false,
        reduce_motion: v.comfort.reduce_motion,
        high_contrast: v.comfort.high_contrast,
        reduce_transparency: v.comfort.reduce_transparency,
        bold_text: v.comfort.bold_text,
        letters: 0,
        min_target: 0.0,
    }
}

fn opposite(d: Direction) -> Option<Direction> {
    match d {
        Direction::Up => Some(Direction::Down),
        Direction::Down => Some(Direction::Up),
        Direction::Left => Some(Direction::Right),
        Direction::Right => Some(Direction::Left),
        _ => None,
    }
}

/// Where an arrow or a stick goes on a screen the app draws itself. Up and down keep to the column, and leave it only at
/// its end. Left and right go to the other column even where nothing is level with where focus is.
fn own_next(scene: &Scene, from: NodeId, direction: Direction) -> Option<NodeId> {
    let here = scene.on_screen(scene.node(from)?).0;
    let in_column = |node: &witty_scene::Node| {
        let there = scene.on_screen(node).0;
        here.right().min(there.right()) - here.x.max(there.x) > 0.0
    };
    let near = |strays, column: bool| witty_scene::spatial::nearest(scene, from, direction, strays, |n| !column || in_column(n));
    match direction {
        Direction::Up | Direction::Down => near(false, true).or_else(|| near(false, false)).or(Some(from)),
        Direction::Left | Direction::Right => near(false, false).or_else(|| near(true, false)).or(Some(from)),
        Direction::Next | Direction::Previous => None,
    }
}

fn is_dark(theme: &screens::Theme) -> bool {
    let [r, g, b, _] = theme.colour("bg").parts().map(u32::from);
    r * 3 + g * 6 + b < 1280
}

fn is_bad(tone: &str) -> bool {
    matches!(tone, "danger" | "error" | "warning")
}

/// With a capital first letter, as a heading has.
fn capitalized(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// A folder's library is headed by the folder's name, which a disk often has in small letters.
fn headed(node: &mut Node, name: &str) {
    for words in node.props.values_mut() {
        if let Value::String(words) = words
            && words.to_lowercase() == name.to_lowercase()
        {
            name.clone_into(words);
        }
    }
    if !matches!(node.component.as_str(), "Shelf" | "Grid" | "Card") {
        node.children.iter_mut().for_each(|n| headed(n, name));
    }
}

/// A path as people read it: their own folder is `~`.
fn from_home(path: &Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    match home.as_deref().filter(|h| h.parent().is_some()).and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => Path::new("~").join(rest).display().to_string(),
        _ => path.display().to_string(),
    }
}

/// The place of a folder's library.
fn library(path: &Path) -> String {
    format!("/library/{}", witty_host::folder_library_id(path))
}

/// Whether part of a page is about other people, who are on a server: its rooms, invites and friends.
fn needs_people(node: &Node) -> bool {
    let to = node.action.as_deref().map_or("", |a| a.to.as_str());
    let page = to.strip_prefix("/page/").unwrap_or_default();
    page.starts_with("wittyplay-together")
        || page.starts_with("wittyplay-room")
        || page.starts_with("wittyplay-privacy")
        || (node.component == "Tab" && node.id == "together")
        || (node.component == "Notice" && node.id == "phone")
}

/// The module's words for a server, as they are where there is none.
fn worded(words: &mut String) {
    for (theirs, ours) in [
        ("WittyPlay Online", "Games"),
        ("this server", "this computer"),
        ("This server", "This computer"),
        ("The server has", "This computer has"),
        ("the server’s", "this computer’s"),
        ("on any device", "later"),
    ] {
        if words.contains(theirs) {
            *words = words.replace(theirs, ours);
        }
    }
}

/// The frame the SDK's look has on a television.
fn television_shell() -> Option<Shell> {
    catalogue::experience("lumen").map(|look| shell_for(look, "tv"))
}

/// The SDK's television profile for a page: type, buttons and margins that are read from a sofa.
fn across_the_room(document: &mut Document) {
    let Some(layout) = &mut document.layout else { return };
    let world = layout.shell.take();
    *layout = profile_for("tv", "");
    layout.shell = world.and_then(|own| television_shell().map(|shell| Shell { world: own.world, ..shell }));
}

/// A module's world keeps its own colors, with the look's accent: the buttons and the focus ring are then the
/// same color on every screen.
fn accented(document: &mut Document, accent: &str) {
    let Some(scope) = document.theme.as_mut().filter(|scope| scope.world.is_some()) else { return };
    let base: themes::Palette = scope.tokens.clone().into_iter().collect();
    let over: themes::Palette = [("accent".to_owned(), accent.to_owned())].into_iter().collect();
    scope.tokens.extend(themes::derive(&base, &over));
}

/// A page without what only a server has.
fn alone(mut document: Document) -> Document {
    fn reword(value: &mut Value) {
        match value {
            Value::Array(all) => all.iter_mut().for_each(reword),
            Value::Object(all) => {
                for (name, value) in all {
                    match value {
                        // What is read, and not an address or a setting's value.
                        Value::String(words) => {
                            if matches!(name.as_str(), "title" | "subtitle" | "label" | "text" | "emptyText" | "emptyHint" | "description")
                            {
                                worded(words);
                            }
                        }
                        other => reword(other),
                    }
                }
            }
            _ => {}
        }
    }
    fn within(node: &mut Node) {
        // A card's words are a game's own. What a list says while it is empty is the module's.
        if !matches!(node.component.as_str(), "Shelf" | "Grid" | "Card") {
            let mut props = Value::Object(std::mem::take(&mut node.props));
            reword(&mut props);
            if let Value::Object(props) = props {
                node.props = props;
            }
        } else {
            for name in ["emptyText", "emptyHint"] {
                if let Some(Value::String(words)) = node.props.get_mut(name) {
                    worded(words);
                }
            }
        }
        node.children.retain(|n| !needs_people(n));
        node.children.iter_mut().for_each(within);
    }
    worded(&mut document.page.title);
    within(&mut document.root);
    buttons_up(&mut document.root);
    document
}

/// The node with this ID.
fn node_named<'a>(node: &'a mut Node, id: &str) -> Option<&'a mut Node> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter_mut().find_map(|child| node_named(child, id))
}

/// Takes away a node that has nothing left in it.
fn without_empty(node: &mut Node, id: &str) {
    node.children.retain(|c| c.id != id || !c.children.is_empty());
    node.children.iter_mut().for_each(|c| without_empty(c, id));
}

/// A game's page with its buttons under its title, as a film's page has them: Play, Favorite, and the other ways to
/// start behind More. The module sends them as rows of a list. Sharing is for a server's people, so it goes.
fn buttons_up(root: &mut Node) {
    let Some(list) = node_named(root, "play").filter(|n| n.component == "List") else { return };
    let row = |name: &str, list: &Node| list.children.iter().position(|c| c.id.strip_prefix("play:") == Some(name));
    let button = |id: &str, label: &str, icon: &str, action: Value| json!({"id": id, "label": label, "icon": icon, "action": action});
    let Some(play) = row("play", list) else { return };
    let play = list.children.remove(play);
    let Some(action) = play.action.as_deref().and_then(|a| serde_json::to_value(a).ok()) else { return };
    let mut first = button("play", play.props.text("title"), "play", action);
    first["primary"] = true.into();
    let mut buttons = vec![first];
    let mut taken = |name: &str| row(name, list).map(|at| list.children.remove(at));
    if let Some(row) = taken("favourite")
        && let Some(action) = row.action.as_deref().and_then(|a| serde_json::to_value(a).ok())
    {
        let mut favorite = button("favourite", "Favorite", "star", action);
        favorite["pressed"] = row.props.get("control").and_then(|c| c["value"].as_bool()).unwrap_or_default().into();
        buttons.push(favorite);
    }
    let after = buttons.len();
    for other in play.props.get("actions").and_then(Value::as_array).into_iter().flatten() {
        let words = |k: &str| other[k].as_str().unwrap_or_default();
        buttons.push(button(words("id"), words("label"), "play", other["action"].clone()));
    }
    if let Some(row) = taken("defaults")
        && let Some(action) = row.action.as_deref().and_then(|a| serde_json::to_value(a).ok())
    {
        buttons.push(button("defaults", row.props.text("title"), "shield", action));
    }
    // Where someone left off is said above the buttons, as it was under Play.
    let left = play.props.text("subtitle").to_owned();
    without_empty(root, "play");
    let Some(header) = header_of(root) else { return };
    if !left.is_empty() {
        header.props.insert("tagline".into(), left.into());
    }
    header.props.insert("menuAfter".into(), after.into());
    header.props.insert("actions".into(), buttons.into());
}

/// The page's header.
fn header_of(node: &mut Node) -> Option<&mut Node> {
    if node.component == "DetailHeader" {
        return Some(node);
    }
    node.children.iter_mut().find_map(header_of)
}

/// The part of the button that goes back, on a page with no menu around it.
const BACK: &str = "back";

impl Window {
    /// The app. The module starts on another thread while the window opens.
    pub fn new(module: PathBuf, data: PathBuf, waker: Waker) -> Self {
        let work = Work::new(module.clone(), data.clone(), waker.clone());
        let problem = work.as_ref().err().map(|e| format!("The app can't start its threads: {e}"));
        let theme = Arc::new(screens::Theme::named("default").expect("the app comes with its themes"));
        let fullscreen = Kept::load(&data).window.is_some_and(|w| w.fullscreen);
        let world = World::new(&waker);
        Self {
            work: work.ok(),
            core: None,
            data,
            module,
            waker,
            problem,
            home: Home::default(),
            trail: vec![],
            world,
            world_works: true,
            wears: world::look("", ""),
            count: 0,
            play: None,
            next: None,
            chrome: None,
            framed: None,
            look: String::new(),
            colours: app_theme(&theme),
            theme,
            worn: None,
            dressed: None,
            toast: None,
            over: false,
            art: Artwork::default(),
            viewport: None,
            waiting: vec![],
            locale: sys_locale::get_locale().unwrap_or_else(|| "en".into()),
            fullscreen,
        }
    }

    fn say(&mut self, words: impl Into<String>, bad: bool, ask: &mut Ask) {
        let words = words.into();
        if words.is_empty() {
            return;
        }
        ask.announce(words.clone());
        ask.refresh();
        self.toast = Some((words, bad, Instant::now() + SAID));
    }

    fn look(&self) -> Look {
        let Some(v) = &self.viewport else { return Look::default() };
        Look {
            width: v.size.0,
            height: v.size.1,
            text_scale: v.comfort.text_scale,
            reduce_motion: v.comfort.reduce_motion,
            high_contrast: v.comfort.high_contrast,
            bold_text: v.comfort.bold_text,
            dark: is_dark(&self.theme),
            locale: self.locale.clone(),
            wears: Some(self.theme.clone()),
            ..Look::default()
        }
    }

    // Where someone is.

    fn on_start(&self) -> bool {
        self.trail.last().is_none_or(|e| e.route == start::ROUTE)
    }

    fn on_world(&self) -> bool {
        self.trail.last().is_some_and(|e| e.route == world::ROUTE)
    }

    /// Where the app starts: in the world once there is a folder of games, and else on the first start's screen.
    fn home_route(&self) -> &'static str {
        if self.world_works && !self.home.folders.is_empty() { world::ROUTE } else { start::ROUTE }
    }

    /// The first start's screen gives way to the world once its folder has been looked through.
    fn settle(&mut self) {
        let first = self.trail.len() == 1 && self.on_start();
        if first && self.home.scanning.is_none() && self.home_route() == world::ROUTE {
            self.trail.clear();
            self.enter(world::ROUTE);
        }
    }

    /// What the start page shows changed.
    fn renew_home(&mut self) {
        let (Some(core), Some(work)) = (&self.core, &self.work) else { return };
        let ours = starter::folder(&self.data);
        let all = core.folders();
        let added = all.iter().any(|f| f.path == ours);
        self.home.starter = starter::state(&self.module, &self.data, added, all.len() > usize::from(added));
        let of = |f: witty_app::Folder| Folder { route: library(&f.path), path: from_home(&f.path), name: capitalized(&f.name) };
        self.home.folders = core.folders().into_iter().map(of).collect();
        self.wears = world::chosen(core);
        work.recent(core);
        work.looks_up(core);
    }

    /// Goes to a place of the app, or to an address of the web. `under`: it is a layer over what shows.
    fn go(&mut self, to: &str, layer: bool, ask: &mut Ask) {
        ask.refresh();
        if ["https://", "http://", "mailto:"].iter().any(|p| to.starts_with(p)) {
            return ask.open_link(to);
        }
        if self.play.is_some() {
            // One game at a time: the open one is saved first.
            self.next = Some(to.to_owned());
            if let (Some(play), Some(work)) = (&mut self.play, &self.work) {
                let wish = play.press("quit", work);
                self.wished(wish, ask);
            }
            return;
        }
        // The world's way to the folders: they are shown over it, and Back returns to it.
        let over = matches!(to, "/page/folders" | "app:libraries");
        let to = match to {
            "/" | "/home" => self.home_route(),
            "/page/folders" | "app:libraries" => start::ROUTE,
            "native:settings" | "native:moduleSettings" => "/settings",
            to => to,
        };
        let ours = to == start::ROUTE || to == world::ROUTE;
        if ours {
            if !(over && self.trail.iter().any(|e| e.route == world::ROUTE)) {
                self.trail.clear();
            }
            self.renew_home();
        } else if !layer && self.chrome.as_ref().is_some_and(|c| c.tabs().any(|tab| tab == to)) {
            // A place of the menu is one step from the start.
            self.trail.truncate(1);
        }
        if self.trail.last().is_some_and(|e| e.route == to) {
            self.trail.pop();
        }
        if self.trail.len() >= DEEPEST {
            self.trail.remove(1);
        }
        if self.trail.is_empty() && !ours {
            self.enter(self.home_route());
        }
        let under = if layer { self.trail.last().and_then(|e| e.place.clone()) } else { None };
        let id = self.enter(to);
        let (Some(core), Some(work)) = (self.core.clone(), &self.work) else { return };
        if !ours {
            let (look, to) = (self.look(), to.to_owned());
            work.ask(async move {
                let place = match under {
                    Some(under) => core.visit_over(&under, &to, &look).await,
                    None => core.visit(&to, &look).await,
                };
                Done::Place(id, place.map_err(|p| said(&p)))
            });
        }
    }

    fn enter(&mut self, route: &str) -> u64 {
        self.count += 1;
        self.trail.push(Entry {
            id: self.count,
            route: route.to_owned(),
            place: None,
            page: None,
            fits: self.viewport.map(|v| v.size),
            stale: false,
            old: false,
            more: vec![],
            asked: HashSet::new(),
            problem: None,
        });
        self.count
    }

    /// A place came. A view of the module's isn't a page: a game is played by the app itself.
    fn came(&mut self, id: u64, place: Result<Place, String>, ask: &mut Ask) {
        let Some(at) = self.trail.iter().position(|e| e.id == id) else { return };
        let view = place.as_ref().ok().and_then(Place::view);
        let Some(view) = view else {
            let e = &mut self.trail[at];
            match place {
                Ok(place) => (e.place, e.stale) = (Some(place), true),
                Err(why) => e.problem = Some(why),
            }
            return;
        };
        self.trail.remove(at);
        match view.name.as_str() {
            "player" => {
                let (Some(core), Some(work)) = (self.core.clone(), &self.work) else { return };
                let Some(want) = Want::of(&view.params) else { return self.say("There is no such game.", true, ask) };
                if self.on_world() {
                    self.world.leave_for(&want.item);
                }
                self.count += 1;
                self.play = Some(Play::new(self.count, want, core, work, self.waker.clone()));
            }
            // The module names a page to use where its view isn't shown.
            "mapping" => self.go("/page/wittyplay-profiles", false, ask),
            "custom-cores" => self.go("/page/wittyplay-custom", false, ask),
            "metadata" => self.go("/page/wittyapp-part?part=game-metadata", false, ask),
            _ => self.say("This part of WittyPlay is only in its web pages.", false, ask),
        }
    }

    /// Does something with the place someone is at, and draws it again.
    fn with_place<F>(&self, what: impl FnOnce(Place, Look) -> F)
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(e) = self.trail.last() else { return };
        if let (Some(place), Some(work)) = (&e.place, &self.work) {
            let (id, doing) = (e.id, what(place.clone(), self.look()));
            work.ask(async move { Done::Again(id, doing.await) });
        }
    }

    /// Something changed in the app: what shows is asked for again now, and the rest when someone comes back to it.
    fn changed(&mut self) {
        self.trail.iter_mut().for_each(|e| e.old = true);
        self.world.renew();
        self.art.renew();
        self.renew_home();
        self.freshen();
    }

    fn freshen(&mut self) {
        if self.trail.last_mut().is_some_and(|e| e.place.is_some() && std::mem::take(&mut e.old)) {
            self.with_place(|place, look| async move { place.again(&look).await.map_err(|p| said(&p)) });
        }
    }

    // Files.

    /// Takes files and folders someone gave the app: a folder's games are found, and a file is played.
    fn take(&mut self, paths: Vec<PathBuf>, ask: &mut Ask) {
        let (Some(core), Some(work)) = (&self.core, &self.work) else { return self.waiting.extend(paths) };
        let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir());
        let mut said = None;
        for f in &folders {
            said = Some(match work.add_folder(core, f) {
                Ok(()) => ("The games in the folder show up as they are found.".to_owned(), false),
                Err(e) => (e, true),
            });
        }
        if let Some(file) = files.first() {
            if files.len() > 1 {
                said = Some(("One game at a time: this is the first of the files.".to_owned(), false));
            }
            work.hand(core, vec![file.to_string_lossy().into_owned()]);
        }
        if !folders.is_empty() {
            self.renew_home();
        }
        if let Some((words, bad)) = said {
            self.say(words, bad, ask);
        }
    }

    fn choose_file(&mut self, ask: &mut Ask) {
        let endings: Vec<String> = self.endings();
        let dialog = rfd::FileDialog::new().set_title("Open a game file").add_filter("Games", &endings).add_filter("All files", &["*"]);
        if let Some(file) = dialog.pick_file() {
            self.take(vec![file], ask);
        }
    }

    fn choose_folder(&mut self, ask: &mut Ask) {
        if let Some(folder) = rfd::FileDialog::new().set_title("Add a games folder").pick_folder() {
            self.take(vec![folder], ask);
        }
    }

    /// The endings of games' files, without their dots.
    fn endings(&self) -> Vec<String> {
        let scan = self.core.as_ref().and_then(|c| c.manifest().extends.scan.as_ref());
        scan.map(|s| s.extensions.iter().map(|e| e.trim_start_matches('.').to_owned()).collect()).unwrap_or_default()
    }

    // What a page asks for.

    fn outcomes(&mut self, all: Vec<Outcome>, ask: &mut Ask) {
        for outcome in all {
            match outcome {
                Outcome::Query(changes) => self
                    .with_place(|place, look| async move { place.param(&look, changes.into_iter().collect()).await.map_err(|p| said(&p)) }),
                Outcome::Run(deed) => self.run(*deed, ask),
                Outcome::Items(url) | Outcome::Reread(url) => {
                    if let Some(e) = self.trail.last_mut().filter(|e| !e.more.contains(&url)) {
                        if url.is_empty() { e.stale = true } else { e.more.push(url) }
                    }
                }
                Outcome::Again | Outcome::RereadPage => {
                    self.with_place(|place, look| async move { place.again(&look).await.map_err(|p| said(&p)) });
                }
                Outcome::Focus(id) => ask.focus(id),
                Outcome::Say(words) => ask.announce(words),
                Outcome::Search(words) => self.go(&format!("/search?q={}", encoded(&words)), false, ask),
                // A page changes how a list is shown by itself, and the app asks for no words.
                Outcome::View { .. } | Outcome::Words { .. } => {}
            }
        }
        ask.refresh();
    }

    fn page_mut(&mut self) -> Option<&mut Page> {
        self.trail.last_mut()?.page.as_deref_mut()
    }

    fn page(&self) -> Option<&Page> {
        self.trail.last()?.page.as_deref().filter(|_| self.play.is_none())
    }

    /// Carries out an action of a page.
    fn run(&mut self, deed: Deed, ask: &mut Ask) {
        let does = &deed.action;
        // The page asks what has to be asked, and gives the action again without its question.
        if !does.confirm.is_empty() || !does.phrase.is_empty() || !does.reauth.is_empty() {
            let asked = self.page_mut().map(|page| page.ask(deed));
            return self.outcomes(asked.unwrap_or_default(), ask);
        }
        match does.kind.as_str() {
            "navigate" => self.go(&does.to.clone(), does.present == "layer", ask),
            "back" => _ = self.back(ask),
            "external" => self.go(&does.url.clone(), false, ask),
            "native" => self.go(&format!("native:{}", does.to), false, ask),
            "copy" => {
                ask.copy(does.params.text("text"));
                self.say("Copied.", false, ask);
            }
            "upload" => {
                let Some(file) = rfd::FileDialog::new().set_title("Choose a file").pick_file() else { return };
                match std::fs::read(&file) {
                    Ok(bytes) => {
                        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        self.answer(
                            |place, look| async move { place.upload(&look, &deed.action, &node_of(&deed), &name, "", bytes).await },
                        );
                    }
                    Err(e) => self.say(format!("The file can't be read: {e}"), true, ask),
                }
            }
            _ => self.answer(|place, look| async move { place.act(&look, &deed.action, &node_of(&deed)).await }),
        }
    }

    fn answer<F>(&self, what: impl FnOnce(Place, Look) -> F)
    where
        F: Future<Output = witty_app::Done> + Send + 'static,
    {
        let Some(e) = self.trail.last() else { return };
        if let (Some(place), Some(work)) = (&e.place, &self.work) {
            let (id, doing) = (e.id, what(place.clone(), self.look()));
            work.ask(async move { Done::Answer(id, Box::new(doing.await)) });
        }
    }

    fn note(&mut self, note: Note, ask: &mut Ask) {
        let words: Vec<String> = [note.title, note.text].into_iter().filter(|w| !w.is_empty()).collect();
        self.say(words.join(". ").replace("?. ", "? "), is_bad(&note.tone), ask);
    }

    fn answered(&mut self, id: u64, done: witty_app::Done, ask: &mut Ask) {
        if let Some(e) = self.trail.iter_mut().find(|e| e.id == id) {
            // Its page changed with it, or says what is wrong.
            e.stale = true;
        }
        if let Some(note) = done.note {
            self.note(note, ask);
        }
        if let Some(words) = done.copy {
            ask.copy(words);
        }
        if let Some(url) = done.web {
            ask.open_link(url);
        }
        if let (Some(file), Some(core), Some(work)) = (done.download, self.core.clone(), &self.work) {
            work.ask(async move {
                match core.read(&file.url).await {
                    Ok(bytes) => Done::Save(file.name, bytes),
                    Err(p) => Done::Say(said(&p), true),
                }
            });
        }
        if done.back || done.close {
            self.back(ask);
            if let Some(e) = self.trail.last_mut() {
                e.stale = true;
            }
        }
        if let Some(go) = done.go {
            if go.present == "replace" {
                self.trail.pop();
            }
            self.go(&go.to, go.present == "layer", ask);
        }
        ask.refresh();
    }

    /// Goes back. `false`: there is nowhere to go back to.
    fn back(&mut self, ask: &mut Ask) -> bool {
        ask.refresh();
        if let (Some(play), Some(work)) = (&mut self.play, &self.work) {
            let wish = play.back(work);
            self.wished(wish, ask);
            return true;
        }
        if let Some(page) = self.page_mut().filter(|p| p.is_asking()) {
            let closed = page.close();
            self.outcomes(closed, ask);
            return true;
        }
        if self.chrome.as_mut().is_some_and(Chrome::close_list) {
            return true;
        }
        // The world goes back within itself, and hears the keys and controllers for that.
        if self.on_world() {
            return true;
        }
        if self.trail.len() < 2 {
            return false;
        }
        self.trail.pop();
        if self.on_start() || self.on_world() {
            self.renew_home();
        }
        self.freshen();
        true
    }

    // Games.

    /// What the player asked for.
    fn wished(&mut self, wish: Wish, ask: &mut Ask) {
        if let Some((words, bad)) = wish.say {
            self.say(words, bad, ask);
        }
        wish.rumbles.into_iter().for_each(|r| ask.rumble(r));
        if wish.fullscreen {
            self.fill(!self.fullscreen, ask);
        }
        if wish.close {
            self.play = None;
            ask.title(crate::NAME);
            self.changed();
            let next = self.next.take().or_else(|| Some(wish.go.clone()).filter(|to| !to.is_empty()));
            if let Some(to) = next {
                self.go(&to, false, ask);
            }
        }
        ask.refresh();
    }

    fn fill(&mut self, on: bool, ask: &mut Ask) {
        self.fullscreen = on;
        ask.fullscreen(on);
    }

    // What came.

    fn done(&mut self, done: Done, ask: &mut Ask) {
        match done {
            Done::Door(Ok(door)) => self.world.serve(door),
            Done::Door(Err(why)) => {
                self.world_works = false;
                self.say(why, true, ask);
            }
            Done::Started(Err(why)) => self.problem = Some(why),
            Done::Started(Ok(core)) => {
                self.look = core.look();
                self.core = Some(core);
                self.renew_home();
                self.go("/", false, ask);
                let waiting = std::mem::take(&mut self.waiting);
                self.take(waiting, ask);
            }
            Done::Happened(what) => self.happened(what, ask),
            Done::Place(id, place) => self.came(id, place, ask),
            Done::Again(id, how) => {
                if let Some(e) = self.trail.iter_mut().find(|e| e.id == id) {
                    e.stale = true;
                }
                if let Err(e) = how {
                    self.say(e, true, ask);
                }
            }
            Done::Answer(id, done) => self.answered(id, *done, ask),
            Done::Recent(games) => self.home.recent = games,
            Done::Starter(how) => {
                self.changed();
                match how {
                    Ok(to) if to.is_empty() => {
                        // With no folder left there is no world to go back to.
                        self.go(if self.home.folders.is_empty() { start::ROUTE } else { "/" }, false, ask);
                        self.say("The starter games were removed.", false, ask);
                    }
                    Ok(to) => self.go(&to, false, ask),
                    Err(why) => self.say(why, true, ask),
                }
            }
            Done::Lookups(on, why) => {
                self.home.lookups = on;
                if let Some(why) = why {
                    self.say(format!("That can't be changed now: {why}"), true, ask);
                }
            }
            Done::Rooms(why) => self.home.closed = why,
            Done::Picture(url, read) => {
                self.art.came(&url, read);
                return ask.redraw();
            }
            Done::Say(words, bad) => self.say(words, bad, ask),
            Done::Save(name, bytes) => {
                let Some(file) = rfd::FileDialog::new().set_title("Save").set_file_name(name).save_file() else { return };
                match witty_app::paths::write(&file, &bytes) {
                    Ok(()) => self.say(format!("Saved in {}.", file.display()), false, ask),
                    Err(e) => self.say(format!("It can't be saved there: {e}"), true, ask),
                }
            }
            Done::Play(number, step) => {
                let picture = matches!(step, play::Step::Heard(play::line::Heard::Picture));
                let (Some(play), Some(work)) = (self.play.as_mut().filter(|p| p.number == number), &self.work) else { return };
                let was = play.takes_hands();
                let wish = play.step(step, work);
                if picture && was {
                    // Only the picture is another: the scene stays.
                    return ask.redraw();
                }
                if !play.title().is_empty() {
                    ask.title(format!("{} – {}", play.title(), crate::NAME));
                }
                self.wished(wish, ask);
            }
        }
        ask.refresh();
    }

    fn happened(&mut self, what: Happened, ask: &mut Ask) {
        match what {
            Happened::Go { route, present } => self.go(&route, present == "layer", ask),
            Happened::Note(note) => self.note(note, ask),
            Happened::Scan { running, found, .. } => {
                self.home.scanning = running.then_some(found);
                if !running {
                    self.changed();
                    self.settle();
                }
            }
            Happened::Changed | Happened::Settings => self.changed(),
            Happened::Live { .. } => self.with_place(|place, look| async move {
                place.tick(&look).await;
                Ok(())
            }),
            Happened::Look { look } => self.look = look,
            Happened::Quit { asked: true } => ask.quit(),
            _ => {}
        }
    }

    // Drawing.

    fn wear(&mut self, light: bool) {
        let light = match self.look.as_str() {
            "light" => true,
            "dark" => false,
            _ => light,
        };
        if self.worn.as_ref().is_some_and(|(look, l)| *look == self.look && *l == light) {
            return;
        }
        if let Some(theme) = screens::Theme::named(if light { "light" } else { "default" }) {
            (self.colours, self.theme) = (app_theme(&theme), Arc::new(theme));
        }
        self.worn = Some((self.look.clone(), light));
    }

    fn page_scene(&mut self, v: &Viewport, before: Option<&Scene>, text: &mut Text) -> Scene {
        let all = space(v);
        let look = self.look();
        let colours = self.colours.clone();
        let letters = parts::letters(v);
        let bar = letters * 3.75;
        // Where a page has no menu, the way back is a button over it.
        let around = |chrome: Option<&Chrome>, document: &Document| {
            let mut room = chrome.map_or_else(|| all.clone(), |c| c.page_space(document));
            if !framed(document) {
                room.insets.top += bar;
            }
            room
        };
        let Some(e) = self.trail.last_mut() else {
            return parts::message(v, text, &colours, crate::NAME, "Starting…");
        };
        // The menu is the page's own, and is made again when it is another.
        if let Some(place) = &e.place {
            let mut menu = place.menu();
            // A phone's dock has room for one word.
            if menu.form_factor == "phone" {
                for item in menu.items.iter_mut().filter(|i| i.id == "menu-gaming") {
                    item.label = "Emulators".into();
                }
            }
            // The app's pages are asked for as a computer's or a phone's; on a television they are drawn as one.
            if v.tv {
                menu.form_factor = "tv".into();
                menu.shell = television_shell();
            }
            let made_for = (format!("{}{}", menu.etag, menu.form_factor), v.size);
            if self.framed.as_ref() != Some(&made_for) {
                let name = ServerName::plain(crate::NAME);
                self.chrome = match self.chrome.take() {
                    Some(old) => old.renewed(menu, name, text),
                    None => Chrome::new(menu, name, &all, &self.theme, text),
                };
                self.framed = Some(made_for);
            }
        }
        if let Some(chrome) = &mut self.chrome {
            chrome.set_look(&all, &self.theme, text);
        }
        if let (Some(place), Some(work)) = (&e.place, &self.work)
            && e.fits != Some(v.size)
        {
            e.fits = Some(v.size);
            let (place, id, look) = (place.clone(), e.id, look.clone());
            work.ask(async move { Done::Again(id, place.fit(&look).await.map_err(|p| said(&p))) });
        }
        if std::mem::take(&mut e.stale)
            && let Some(mut document) = e.place.as_ref().and_then(Place::document).map(alone)
        {
            accented(&mut document, &self.theme.colour("accent").to_string());
            if v.tv {
                across_the_room(&mut document);
            }
            if let Some(folder) = self.home.folders.iter().find(|f| f.route == e.route) {
                headed(&mut document.root, &folder.name);
                if document.page.title.to_lowercase() == folder.name.to_lowercase() {
                    document.page.title.clone_from(&folder.name);
                }
            }
            match &mut e.page {
                Some(page) => page.replace(document, text),
                none => {
                    let room = around(self.chrome.as_ref(), &document);
                    *none = Some(Box::new(Page::new(document, room, &self.theme, text)));
                }
            }
            e.asked.clear();
        }
        let Some(page) = &mut e.page else {
            let (title, words) = e.problem.as_deref().map_or((crate::NAME, "Loading…"), |why| ("This page can't be shown", why));
            return parts::message(v, text, &colours, title, words);
        };
        page.set_theme(&self.theme, text);
        let room = around(self.chrome.as_ref(), page.document());
        let mut scene = page.scene(&room, before, text);
        // Lists that are nearly seen to their end go on.
        let wanted: Vec<String> = page.wanted().map(str::to_owned).chain(std::mem::take(&mut e.more)).collect();
        for url in wanted.into_iter().filter(|url| e.asked.insert(url.clone())) {
            let node = url.split_once("/sections/").and_then(|(_, r)| r.split(['/', '?']).next()).unwrap_or_default().to_owned();
            if let (Some(place), Some(work)) = (e.place.clone(), &self.work) {
                let id = e.id;
                work.ask(async move { Done::Again(id, place.more(&node, &url).await.map_err(|p| said(&p))) });
            }
        }
        if let Some(chrome) = &mut self.chrome {
            chrome.show(page.document(), scene.scrollers.first().is_some_and(|s| s.offset > 0.0));
            chrome.set_dock(page.dock_height());
            if let Some((w, h)) = page.side_dock()
                && let Some(at) = chrome.dock_at(page.document(), w, h)
            {
                page.place_side_dock(&mut scene, at);
            }
            chrome.paint(&mut scene, before, text);
        }
        if !framed(page.document()) {
            let ground = Paint::Box { fill: Fill::Solid(colours.background), radius: 0.0, border: None };
            let mut d = parts::Draw::new(&mut scene, text, &colours, letters, v.tv);
            d.push("back/bar", Rect::new(0.0, 0.0, v.size.0, all.insets.top + bar), ground);
            let button = parts::Press::new(BACK, "Back");
            let at = Rect::new(all.insets.left + letters, all.insets.top + letters * 0.5, letters * 5.5, letters * 2.75);
            d.button(&button, at);
        }
        page.overlay(&mut scene, before, &all, text);
        scene
    }

    /// The world over the window. What is said lies under it, as nothing can be drawn on top of a web view.
    fn world_scene(&mut self, v: &Viewport, text: &mut Text) -> Scene {
        let letters = parts::letters(v);
        let ground = self.wears.colours.background;
        let mut scene = Scene::new(crate::NAME, v.size, &self.wears.colours);
        let paint = Paint::Box { fill: Fill::Solid(ground), radius: 0.0, border: None };
        scene.push("world/ground", Rect::new(0.0, 0.0, v.size.0, v.size.1), None, paint);
        let band = if self.toast.is_some() { letters * 3.5 } else { 0.0 };
        let area = witty_webview::Bounds {
            x: v.insets.left,
            y: v.insets.top,
            width: (v.size.0 - v.insets.left - v.insets.right).max(1.0),
            height: (v.size.1 - v.insets.top - v.insets.bottom - band).max(1.0),
        };
        if let Err(why) = self.world.show(area, ground) {
            log::error!("The games world can't be shown: {why}");
            self.world_works = false;
            self.world.close();
            self.trail.clear();
            self.enter(start::ROUTE);
            self.toast = Some((why, true, Instant::now() + SAID));
            return self.scene(v, None, text);
        }
        if let Some((words, bad, _)) = &self.toast {
            let style = witty_scene::TextStyle::new(letters, self.wears.colours.text).lines(2).centered();
            let mut d = parts::Draw::new(&mut scene, text, &self.wears.colours, letters, v.tv);
            let role = if *bad { witty_scene::Role::Alert } else { witty_scene::Role::Status };
            d.words("said", words, style, role, (letters, area.y + area.height + letters * 0.5, v.size.0 - letters * 2.0));
        }
        scene
    }

    /// The menu around the page, when there is one to see.
    fn frame(&self) -> Option<&Chrome> {
        self.chrome.as_ref().filter(|c| c.is_shown() && self.page().is_some())
    }

    /// One of the start page's parts was pressed.
    fn pressed(&mut self, part: &str, ask: &mut Ask) {
        match part {
            BACK => _ = self.back(ask),
            "open" => self.choose_file(ask),
            "add" => self.choose_folder(ask),
            "settings" => self.go("/settings", false, ask),
            "starter" => {
                if let (Some(core), Some(work)) = (self.core.clone(), &self.work) {
                    let adds = starter::add(core, self.module.clone(), self.data.clone());
                    work.ask(async move { Done::Starter(adds.await) });
                    self.say("Getting the games ready…", false, ask);
                }
            }
            "starter-remove" => {
                if let (Some(core), Some(work)) = (self.core.clone(), &self.work) {
                    let takes = starter::remove(core, self.module.clone(), self.data.clone());
                    work.ask(async move { Done::Starter(takes.await.map(|()| String::new())) });
                }
            }
            "lookups" => {
                if let (Some(core), Some(work)) = (&self.core, &self.work) {
                    work.look_up(core, !self.home.lookups);
                }
            }
            "credits" => {
                let beside = |p: &Path| p.join("credits/index.html");
                let program = std::env::current_exe().unwrap_or_default();
                let folder = program.parent().unwrap_or(Path::new("."));
                let file = [beside(folder), beside(&folder.join("../Resources"))].into_iter().find(|f| f.is_file());
                match file.map(open::that_detached) {
                    Some(Ok(())) => {}
                    Some(Err(e)) => self.say(format!("The credits can't be opened: {e}"), true, ask),
                    None => self.say("The credits come with the installed app.", false, ask),
                }
            }
            _ => {
                if let Some(id) = part.strip_prefix("game/") {
                    self.go(&format!("/play/{id}"), false, ask);
                } else if let Some(f) = part.strip_prefix("folder/").and_then(|n| self.home.folders.get(n.parse::<usize>().ok()?)) {
                    self.go(&f.route.clone(), false, ask);
                }
            }
        }
    }
}

/// The node of a page an action is of.
fn node_of(deed: &Deed) -> String {
    deed.control.clone().or_else(|| deed.form.clone()).unwrap_or_else(|| deed.section.clone())
}

/// Words as part of an address.
fn encoded(words: &str) -> String {
    witty_api::rt::escape(words).to_string()
}

/// What [`crate::snapshot`] waits for.
impl Window {
    /// Whether the starter games can be added.
    pub fn offers_starter(&self) -> bool {
        self.core.is_some() && self.home.starter == starter::Starter::Offered
    }

    /// Whether a game is on the screen.
    pub fn is_playing(&self) -> bool {
        self.play.as_ref().is_some_and(Play::takes_hands)
    }
}

impl App for Window {
    fn attach(&mut self, window: witty_shell::RawWindowHandle) {
        self.world.attach(window);
    }

    fn scene(&mut self, v: &Viewport, before: Option<&Scene>, text: &mut Text) -> Scene {
        self.viewport = Some(*v);
        self.wear(v.comfort.light);
        if let Some(before) = before {
            for page in self.trail.iter_mut().filter_map(|e| e.page.as_deref_mut()) {
                page.leave(before);
            }
        }
        let colours = self.colours.clone();
        let in_world = self.problem.is_none() && self.play.is_none() && self.core.is_some() && self.on_world();
        if !in_world {
            self.world.hide();
        }
        let mut scene = if let Some(problem) = &self.problem {
            parts::message(v, text, &colours, "WittyPlay can't start", problem)
        } else if let Some(play) = &mut self.play {
            {
                play.lights = self.wears.glows;
                play.scene(v, &self.wears.colours, before, text)
            }
        } else if in_world {
            return self.world_scene(v, text);
        } else if self.core.is_some() && self.on_start() {
            start::scene(v, &self.home, &self.wears, self.trail.len() > 1, before, text)
        } else {
            self.page_scene(v, before, text)
        };
        let letters = parts::letters(v);
        if let Some((words, bad, _)) = &self.toast {
            parts::toast(&mut scene, text, &colours, letters, words, *bad);
        }
        if self.over {
            let Rgba([r, g, b, _]) = colours.background;
            parts::drop_here(&mut scene, text, &colours, letters, Rgba([r, g, b, 200]));
        }
        scene
    }

    fn next(&self, scene: &Scene, from: NodeId, direction: Direction) -> Option<NodeId> {
        // The app's own screens stand in two columns: up and down stay in the one they are in.
        if self.play.is_some() || (self.core.is_some() && self.on_start()) {
            return own_next(scene, from, direction);
        }
        let page = self.page().filter(|p| !p.is_asking())?;
        let place = |id: NodeId| scene.node(id).map(|node| scene.on_screen(node).0).unwrap_or_default();
        let Some(chrome) = self.frame() else {
            // A page with no menu has the button that goes back above it.
            let back = parts::id(BACK);
            if from == back {
                return (direction == Direction::Down).then(|| page.towards(scene, place(from), direction)).flatten();
            }
            let up = || (direction == Direction::Up && scene.node(back).is_some()).then_some(back);
            return page.next(scene, from, direction).or_else(up);
        };
        // Staying says there is nowhere to go, which the window's own order would otherwise find.
        let stay = || (!matches!(direction, Direction::Next | Direction::Previous)).then_some(from);
        let found = match chrome.stop_of(from) {
            Some(stop) => chrome.next(stop, direction).or_else(|| {
                let out = chrome.edge().and_then(opposite) == Some(direction);
                out.then(|| page.towards(scene, place(from), direction)).flatten()
            }),
            None => page
                .next(scene, from, direction)
                .or_else(|| (chrome.edge() == Some(direction)).then(|| chrome.enter(place(from))).flatten())
                .or_else(|| page.stray(scene, from, direction)),
        };
        found.or_else(stay)
    }

    fn keeps(&self, _: &Scene, from: NodeId, direction: Direction) -> bool {
        self.page().is_some_and(|page| page.keeps(from, direction))
    }

    fn focused(&mut self, scene: &Scene, id: NodeId) -> bool {
        if self.page().is_none() {
            return false;
        }
        let stop = self.frame().and_then(|c| c.stop_of(id));
        if stop.is_none()
            && let Some(page) = self.page_mut()
        {
            page.focused(scene, id);
        }
        self.chrome.as_mut().is_some_and(|c| c.focus_in(stop))
    }

    fn hovered(&mut self, _: &Scene, id: Option<NodeId>) -> bool {
        let Some(chrome) = self.frame() else { return false };
        let over = id.is_some_and(|id| chrome.stop_of(id).is_some());
        self.chrome.as_mut().is_some_and(|c| c.hover(over))
    }

    fn scrolled(&mut self, scene: &Scene) -> bool {
        let moved = scene.scrollers.first().is_some_and(|s| s.offset > 0.0);
        self.frame().is_some() && self.chrome.as_mut().is_some_and(|c| c.scroll(moved))
    }

    fn reveal(&self, scene: &mut Scene, id: NodeId) {
        match self.page() {
            Some(page) => page.reveal(scene, id),
            None => scene.reveal(id),
        }
    }

    fn pictures(&mut self) -> &mut Pictures {
        &mut self.art.pictures
    }

    fn sources(&mut self) -> (&mut Pictures, Option<Video<'_>>) {
        let scale = self.viewport.map_or(1.0, |v| v.scale);
        (&mut self.art.pictures, self.play.as_ref().and_then(|p| p.video(scale)))
    }

    fn showing(&mut self, url: &str, width: u32, height: u32) {
        if let (Some(core), Some(work)) = (&self.core, &self.work)
            && self.art.wants(url, (width, height))
        {
            work.picture(core, url.to_owned(), (width, height));
        }
    }

    fn act(&mut self, action: Action, ask: &mut Ask) {
        ask.refresh();
        match action {
            Action::Control { node, part } if node == parts::OWN => {
                if let (Some(play), Some(work)) = (&mut self.play, &self.work) {
                    let wish = play.press(&part, work);
                    self.wished(wish, ask);
                } else {
                    self.pressed(&part, ask);
                }
            }
            Action::Control { node, part } => {
                let outcomes = self.page_mut().map(|page| page.press(&node, &part));
                self.outcomes(outcomes.unwrap_or_default(), ask);
            }
            Action::Frame(stop) => {
                if let Some(action) = self.chrome.as_mut().and_then(|c| c.pick(stop)) {
                    self.act(action, ask);
                }
            }
            Action::Navigate(to) => self.go(&to, false, ask),
            Action::Back => _ = self.back(ask),
            Action::Command { op, item, section, params, confirm } => {
                let params = serde_json::from_str(&params).unwrap_or_default();
                let action = Does { kind: "command".into(), op, item, params, confirm, ..Does::default() };
                self.run(Deed { action, section, ..Deed::default() }, ask);
            }
            Action::Play { item, .. } => self.go(&format!("/play/{item}"), false, ask),
            Action::App(name) => log::warn!("Nothing does {name}"),
        }
    }

    fn event(&mut self, event: Event, ask: &mut Ask) -> bool {
        match &event {
            Event::FilesOver(_) | Event::FilesLeft => {
                self.over = matches!(event, Event::FilesOver(_)) && self.problem.is_none();
                ask.refresh();
                return self.problem.is_none();
            }
            Event::FilesDropped(paths) | Event::FilesOpened(paths) => {
                self.over = false;
                ask.refresh();
                self.take(paths.clone(), ask);
                return true;
            }
            Event::Hidden => {
                if let Some(play) = &mut self.play {
                    play.let_go();
                }
                return false;
            }
            Event::Back => return self.back(ask),
            Event::Key { key: Key::Named(NamedKey::F11), .. } => {
                self.fill(!self.fullscreen, ask);
                return true;
            }
            Event::Key { key: Key::Char(c), ctrl: true, .. } => match c {
                'o' => {
                    self.choose_file(ask);
                    return true;
                }
                'w' | 'q' => {
                    ask.quit();
                    return true;
                }
                ',' if self.play.is_none() => {
                    self.go("/settings", false, ask);
                    return true;
                }
                _ => {}
            },
            _ => {}
        }
        if self.play.is_some() {
            return false;
        }
        let Some(page) = self.page_mut() else { return false };
        let outcomes = match &event {
            Event::Type(field, words) => page.type_into(*field, Some(words)),
            Event::Erase(field) => page.type_into(*field, None),
            Event::SetValue(node, to) => page.set_value(*node, *to),
            Event::Left | Event::Right => {
                let on = event == Event::Right;
                page.step(on).or_else(|| page.swiped(on).then(Vec::new))
            }
            Event::Context(node) => page.context(*node, false),
            Event::Key { key: Key::Named(NamedKey::F5), .. } => Some(vec![Outcome::Again]),
            _ => None,
        };
        let Some(outcomes) = outcomes else { return false };
        self.outcomes(outcomes, ask);
        true
    }

    fn plays(&self) -> bool {
        self.play.as_ref().is_some_and(Play::takes_hands)
    }

    fn played(&mut self, input: Input, ask: &mut Ask) -> bool {
        let (Some(play), Some(work)) = (&mut self.play, &self.work) else { return false };
        let finger = matches!(input, Input::Finger { .. });
        let Some(wish) = play.input(input, work) else { return false };
        if finger || !play.takes_hands() || wish.say.is_some() || !wish.rumbles.is_empty() {
            // What is pressed is drawn, or something opened.
            self.wished(wish, ask);
        }
        true
    }

    fn pointing(&mut self, _: f32, _: f32) {
        if let Some(play) = &mut self.play {
            play.pointing();
        }
    }

    fn bare(&self) -> bool {
        self.play.as_ref().is_some_and(Play::bare)
    }

    fn goes_back(&self) -> bool {
        self.play.is_some()
            || self.trail.len() > 1
            || self.page().is_some_and(Page::is_asking)
            || self.chrome.as_ref().is_some_and(Chrome::list_open)
    }

    fn wake(&mut self, ask: &mut Ask) {
        let now = Instant::now();
        self.world.pump(now);
        if self.toast.as_ref().is_some_and(|(.., until)| *until <= now) {
            self.toast = None;
            ask.refresh();
        }
        for done in self.work.as_ref().map(Work::arrived).unwrap_or_default() {
            self.done(done, ask);
        }
        if let (Some(play), Some(work)) = (&mut self.play, &self.work) {
            let was = play.bare();
            let wish = play.wake(work);
            if play.wants_scene() || was != play.bare() {
                ask.refresh();
            }
            if wish.say.is_some() || wish.close || !wish.rumbles.is_empty() {
                self.wished(wish, ask);
            }
        } else if let Some(page) = self.page_mut().filter(|p| p.alarm().is_some_and(|at| at <= now)) {
            let outcomes = page.wake(now);
            self.outcomes(outcomes, ask);
        }
        let ground = self.theme.colour("bg");
        if self.dressed != Some(ground) {
            // The system's own title bar goes with the theme.
            self.dressed = Some(ground);
            let part = |token: &str| Rgba(self.theme.colour(token).over(ground).parts());
            ask.dark_window(is_dark(&self.theme), ["bg", "fg", "border"].map(part));
        }
    }

    fn alarm(&self) -> Option<Instant> {
        let page = self.page().and_then(Page::alarm);
        let play = self.play.as_ref().and_then(Play::alarm);
        let world = self.world.due(Instant::now());
        self.toast.as_ref().map(|(.., until)| *until).into_iter().chain(page).chain(play).chain(world).min()
    }

    fn closing(&mut self, g: &Geometry) {
        // The web view goes before the window it is in.
        self.world.close();
        let window = Some(Was { size: g.size, position: g.position, fullscreen: g.fullscreen });
        Kept { window }.save(&self.data);
        if let (Some(core), Some(work)) = (self.core.take(), &self.work) {
            let game = self.play.take().and_then(|p| p.session());
            work.finish(async move {
                if let Some(sid) = game {
                    // The person closed the window in the middle of it: they go on from here next time.
                    play::stop(&core, &sid, true).await;
                }
                core.stop().await;
            });
        }
    }
}
