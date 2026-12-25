// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's data sources (`screens.json` "sources"): the rows its pages and shelves show.
//! Each is registered with `Module::source` and answers for the person the page
//! is for (`Cx::person`).
//!
//! A source answers rows, the one shape every card reads (`id`, `kind`, `title`, ...). A viewer with
//! no id, or whose profile may not play games (`games` in `limits`), is given none of the online
//! sources; the store's are an administrator's alone.

pub mod consoles;
#[cfg(test)]
mod consoles_tests;
pub mod custom;
pub mod edit;
pub mod emulators;
pub mod file;
pub mod game;
pub mod keep;
pub mod library;
pub mod library_console;
pub mod looks;
pub mod online;
pub mod options;
#[cfg(test)]
mod page_tests;
pub mod profiles;
pub mod review;
pub(crate) mod shape;
pub mod store;
#[cfg(test)]
mod tests;

use crate::app::App;
use crate::scans::Scan;
use crate::web::Who;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use witty::host::{HostClient, Library};
use witty::module::{DevicePlatform, SourceAnswer, SourceRequest};
use witty::{Cx, Problem};

/// A row of a source: the one shape every card reads (`id`, `kind`, `title`, ...).
pub type Row = std::collections::BTreeMap<String, serde_json::Value>;

/// The sources, by the names `screens.json` gives them.
pub const NAMES: &[&str] = &[
    "wittyplay.consoles",
    "wittyplay.consolesNote",
    "wittyplay.libraryConsoles",
    "wittyplay.recent",
    "wittyplay.collections",
    "wittyplay.friends",
    "wittyplay.rooms",
    "wittyplay.room",
    "wittyplay.invites",
    "wittyplay.saveStates",
    "wittyplay.memories",
    "wittyplay.privacy",
    "wittyplay.kidsFriends",
    "wittyplay.controllers",
    "wittyplay.library",
    "wittyplay.game",
    "wittyplay.gameFacts",
    "wittyplay.gameHow",
    "wittyplay.gameVersions",
    "wittyplay.gameLinks",
    "wittyplay.consoleLinks",
    "wittyplay.gameEdit",
    "wittyplay.gamePictures",
    "wittyplay.gameSaves",
    "wittyplay.achievements",
    "wittyplay.cheats",
    "wittyplay.patches",
    "wittyplay.gameNote",
    "wittyplay.playSettings",
    "wittyplay.coreOptions",
    "wittyplay.controllerProfiles",
    "wittyplay.profileButtons",
    "wittyplay.background",
    "wittyplay.storeConsoles",
    "wittyplay.storeEmulators",
    "wittyplay.emulatorHost",
    "wittyplay.emulatorPrograms",
    "wittyplay.emulatorSettings",
    "wittyplay.customCores",
    "wittyplay.stagedCore",
    "wittyplay.customConsoles",
    "wittyplay.serverFacts",
    "wittyplay.setup",
    "wittyplay.starter",
    "wittyplay.refresh",
    "wittyplay.consolePhotos",
    "wittyplay.onlineLookups",
    "wittyplay.performance",
    "wittyplay.review",
    "wittyplay.reviewFile",
    "wittyplay.matches",
    "wittyplay.looks",
    "wittyplay.file",
    "wittyplay.convert",
];

/// The sources only an administrator is given rows of.
const STORE: &[&str] = &[
    "wittyplay.gameEdit",
    "wittyplay.gamePictures",
    "wittyplay.review",
    "wittyplay.reviewFile",
    "wittyplay.matches",
    "wittyplay.looks",
    "wittyplay.file",
    "wittyplay.convert",
    "wittyplay.storeConsoles",
    "wittyplay.storeEmulators",
    "wittyplay.emulatorHost",
    "wittyplay.emulatorPrograms",
    "wittyplay.customCores",
    "wittyplay.stagedCore",
    "wittyplay.customConsoles",
    "wittyplay.serverFacts",
    "wittyplay.setup",
    "wittyplay.starter",
    "wittyplay.refresh",
    "wittyplay.consolePhotos",
    "wittyplay.onlineLookups",
    "wittyplay.performance",
    "wittyplay.review",
    "wittyplay.reviewFile",
    "wittyplay.matches",
    "wittyplay.looks",
    "wittyplay.file",
    "wittyplay.convert",
];

/// Who a source is answering for.
#[derive(Debug, Clone, Default)]
pub struct Viewer {
    /// The profile's number; 0 for nobody.
    pub id: i64,
    /// An administrator.
    pub admin: bool,
    /// `adult`, `kids`, `guest` or "".
    pub kind: String,
    /// Parental switches turned off (`games` among them: may not play).
    pub cannot: Vec<String>,
    /// The profile has limits: what it may see of a library is asked of the host, game by game.
    pub limited: bool,
    /// The page is drawn in a browser, which has no way to light a controller from here.
    pub web: bool,
}

impl Viewer {
    /// The person behind a call.
    pub fn of(app: &App, cx: &Cx) -> Viewer {
        match cx.person() {
            Some(p) => Viewer {
                id: app.person(&p.id).unwrap_or(0),
                admin: p.admin,
                kind: p.profile.clone().unwrap_or_default(),
                cannot: p.limits.clone(),
                limited: p.limited,
                web: cx.device().is_some_and(|d| d.platform == DevicePlatform::Web),
            },
            None => Viewer::default(),
        }
    }

    /// May play nothing here: nobody, or a profile with games turned off.
    pub fn no_games(&self) -> bool {
        self.id <= 0 || games_off(&self.cannot)
    }
}

/// Whether a profile's limits turn games off.
pub fn games_off(limits: &[String]) -> bool {
    limits.iter().any(|c| c == "games" || c == "wittyplay.games")
}

/// What a source was asked.
pub struct Ask {
    /// The source's parameters.
    pub params: Map<String, Value>,
    /// Where the page starts.
    pub offset: usize,
    /// How many, at most (0: all).
    pub limit: usize,
}

impl Ask {
    /// Reads a request.
    pub fn of(req: &SourceRequest) -> Ask {
        let params: Map<String, Value> = req.params.clone().into_iter().collect();
        let offset = req.cursor.as_deref().and_then(|c| c.parse().ok()).unwrap_or(0);
        let mut limit = req.limit.filter(|l| *l > 0).unwrap_or(0) as usize;
        let own = Ask { params, offset, limit }.int("limit");
        if own > 0 && (limit == 0 || own < limit as i64) {
            limit = own as usize;
        }
        Ask { params: req.params.clone().into_iter().collect(), offset, limit }
    }

    /// A parameter the page may have written as a string or a number ("" when it has none).
    pub fn str(&self, k: &str) -> String {
        match self.params.get(k) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => {
                let whole = n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64));
                whole.map_or_else(|| n.to_string(), |i| i.to_string())
            }
            Some(Value::Bool(b)) => b.to_string(),
            _ => String::new(),
        }
    }

    /// A parameter as a number (0 when it isn't one).
    pub fn int(&self, k: &str) -> i64 {
        self.str(k).parse().unwrap_or(0)
    }
}

/// One page of a source's rows: as many as `limit` (all, with none) from `offset`.
pub fn page(all: Vec<Row>, offset: usize, limit: usize) -> SourceAnswer {
    let total = all.len();
    if offset >= total {
        return SourceAnswer { total: Some(total as i64), ..Default::default() };
    }
    let mut rest: Vec<Row> = all.into_iter().skip(offset).collect();
    let more = limit > 0 && rest.len() > limit;
    if more {
        rest.truncate(limit);
    }
    SourceAnswer { items: rest, next: more.then(|| (offset + limit).to_string()), total: Some(total as i64), ..Default::default() }
}

// ---------------------------------------------------------------- rows

/// A row being built. Empty things are left out.
pub struct Item(pub Row);

/// A new row.
pub fn item(id: impl Into<String>, kind: &str, title: impl Into<String>) -> Item {
    let mut r = Row::new();
    r.insert("id".into(), Value::String(id.into()));
    r.insert("kind".into(), Value::String(kind.into()));
    r.insert("title".into(), Value::String(title.into()));
    Item(r)
}

impl Item {
    fn put(mut self, k: &str, v: Value) -> Self {
        self.0.insert(k.into(), v);
        self
    }
    /// A text field, left out when there is nothing in it.
    pub fn text(self, k: &str, s: impl Into<String>) -> Self {
        let s = s.into();
        if s.is_empty() { self } else { self.put(k, Value::String(s)) }
    }
    /// The second line.
    pub fn sub(self, s: impl Into<String>) -> Self {
        self.text("subtitle", s)
    }
    /// Its icon.
    pub fn icon(self, s: &str) -> Self {
        self.text("icon", s)
    }
    /// The text at the row's end.
    pub fn trailing(self, s: impl Into<String>) -> Self {
        self.text("trailing", s)
    }
    /// Where it opens.
    pub fn route(self, s: impl Into<String>) -> Self {
        self.text("route", s)
    }
    /// A tagline (the room's code is shown as one).
    pub fn tagline(self, s: impl Into<String>) -> Self {
        self.text("tagline", s)
    }
    /// What a QR code stands for.
    pub fn link(self, s: impl Into<String>) -> Self {
        self.text("link", s)
    }
    /// How many things it holds.
    pub fn count(self, n: i64) -> Self {
        if n == 0 { self } else { self.put("count", json!(n)) }
    }
    /// Short labels.
    pub fn badges<I: IntoIterator<Item = S>, S: Into<String>>(self, b: I) -> Self {
        let v: Vec<String> = b.into_iter().map(Into::into).collect();
        if v.is_empty() { self } else { self.put("badges", json!(v)) }
    }
    /// Adds one label.
    pub fn badge(mut self, s: &str) -> Self {
        let mut v = match self.0.remove("badges") {
            Some(Value::Array(a)) => a,
            _ => vec![],
        };
        v.push(json!(s));
        self.put("badges", Value::Array(v))
    }
    /// What activating it does.
    pub fn action(self, a: Value) -> Self {
        self.put("action", a)
    }
    /// The buttons of its detail panel.
    pub fn actions(self, a: Vec<Value>) -> Self {
        if a.is_empty() { self } else { self.put("actions", Value::Array(a)) }
    }
    /// A control drawn in the row.
    pub fn control(self, c: Value) -> Self {
        self.put("control", c)
    }
    /// A picture, by kind.
    pub fn image(mut self, kind: &str, url: impl Into<String>) -> Self {
        let url = url.into();
        let mut m = match self.0.remove("images") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        m.insert(kind.into(), Value::String(url));
        self.put("images", Value::Object(m))
    }
    /// Any other field.
    pub fn set(self, k: &str, v: Value) -> Self {
        self.put(k, v)
    }
    /// The finished row.
    pub fn done(self) -> Row {
        self.0
    }
}

/// An action that opens a route of the app.
pub fn nav(to: impl Into<String>) -> Value {
    json!({"type": "navigate", "to": to.into()})
}

/// An action that opens a route as a layer over the screen.
pub fn nav_layer(to: impl Into<String>) -> Value {
    json!({"type": "navigate", "to": to.into(), "as": "layer"})
}

/// An action that runs one of the module's commands.
pub fn cmd(op: &str, item: impl Into<String>) -> Value {
    json!({"type": "command", "op": op, "item": item.into()})
}

/// A command with parameters.
pub fn cmd_with(op: &str, item: impl Into<String>, params: Value) -> Value {
    json!({"type": "command", "op": op, "item": item.into(), "params": params})
}

/// A command asking first.
pub fn cmd_confirm(op: &str, item: impl Into<String>, confirm: &str) -> Value {
    json!({"type": "command", "op": op, "item": item.into(), "confirm": confirm})
}

/// A button of a row's detail panel.
pub fn button(id: &str, label: impl Into<String>, glyph: &str, action: Value) -> Value {
    json!({"id": id, "label": label.into(), "glyph": glyph, "action": action})
}

/// A switch.
pub fn switch(name: &str, value: bool) -> Value {
    let mut c = json!({"type": "switch", "value": value});
    if !name.is_empty() {
        c["name"] = json!(name);
    }
    c
}

/// "1 game", "2 games".
pub fn plural(n: i64, one: &str, many: &str) -> String {
    if n == 1 { one.into() } else { many.into() }
}

/// Writes n with commas: 2,292.
pub fn thousands(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) && c != '-' {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Registers every source on the module.
pub fn register(m: witty::Module, app: &Arc<App>) -> witty::Module {
    let mut m = m;
    for name in NAMES {
        let app = app.clone();
        m = m.source(name.strip_prefix("wittyplay.").unwrap_or(name), move |cx, req| answer(app.clone(), cx, name, req));
    }
    m
}

async fn answer(app: Arc<App>, cx: Cx, name: &'static str, req: SourceRequest) -> Result<SourceAnswer, Problem> {
    let who = Viewer::of(&app, &cx);
    let ask = Ask::of(&req);
    let module = cx.host_as_module();
    let ctx = Ctx { app: &app, host: cx.host(), module, who: &who, ask: &ask };
    Ok(match answer_for(&ctx, name).await {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!(cat = "games", source = name, err = %e.message, "a source failed");
            return Err(e.into());
        }
    })
}

/// What a source needs to answer.
pub struct Ctx<'a> {
    /// The app.
    pub app: &'a App,
    /// The host, asked as the person.
    pub host: &'a HostClient,
    /// The host, asked as the module: what the games index is made from.
    pub module: &'a HostClient,
    /// Who it is for.
    pub who: &'a Viewer,
    /// What was asked.
    pub ask: &'a Ask,
}

impl Ctx<'_> {
    /// The person, as the module's routes know them.
    pub fn asker(&self) -> Who {
        Who {
            id: self.who.id,
            admin: self.who.admin,
            profile: self.who.kind.clone(),
            limits: self.who.cannot.clone(),
            limited: self.who.limited,
            ..Default::default()
        }
    }
}

/// A card for each games library (or the one named) being scanned now that the person may open, saying how far it has
/// got: what a page shows while it has no game to list.
async fn scanning_cards(c: &Ctx<'_>, library: &str) -> Result<Vec<Row>, crate::web::Fail> {
    let card = |(l, s): (Library, Scan)| {
        let found = format!("{} {} found so far", thousands(s.found as i64), plural(s.found as i64, "game", "games"));
        item(format!("scan-{}", l.id), "view", format!("Scanning {}", l.name)).sub(found).icon("history").done()
    };
    Ok(scans_seen(c, library).await?.into_iter().map(card).collect())
}

/// The games libraries (or the one named) being scanned now that the person may open.
async fn scans_seen(c: &Ctx<'_>, library: &str) -> Result<Vec<(Library, Scan)>, crate::web::Fail> {
    if c.app.scans.idle() {
        return Ok(vec![]);
    }
    let libs = crate::api::listing::games_libraries(c.host).await?;
    let wanted = libs.into_iter().filter(|l| library.is_empty() || l.id == library);
    Ok(wanted.filter_map(|l| c.app.scans.of(&l.id).map(|s| (l, s))).collect())
}

/// Answers one source for a person (the part the tests call with their own host).
pub async fn answer_for(c: &Ctx<'_>, name: &str) -> Result<SourceAnswer, crate::web::Fail> {
    // A page for nobody, or a profile that may not play games, has none of these; the store is an
    // administrator's alone.
    if c.who.no_games() || (STORE.contains(&name) && !c.who.admin) {
        return Ok(SourceAnswer::default());
    }
    let answer = match name {
        "wittyplay.consoles" => consoles::answer(c).await?,
        "wittyplay.consolesNote" => page(consoles::note(c).await, c.ask.offset, c.ask.limit),
        "wittyplay.libraryConsoles" => page(library_console::rows(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.library" => library::library(c).await?,
        "wittyplay.collections" => online::collections(c).await?,
        "wittyplay.game" => {
            let rows = game::rows(c, name).await?;
            // While a game is being got ready the app asks again, so the page says how far it is without a press.
            let refresh_sec = game::still_getting_ready(&rows).then_some(game::READY_AGAIN);
            SourceAnswer { refresh_sec, ..page(rows, c.ask.offset, c.ask.limit) }
        }
        "wittyplay.gameSaves" | "wittyplay.achievements" | "wittyplay.cheats" | "wittyplay.patches" | "wittyplay.gameNote" => {
            page(keep::rows(c, name).await?, c.ask.offset, c.ask.limit)
        }
        "wittyplay.gameEdit" | "wittyplay.gamePictures" => page(edit::rows(c, name).await?, c.ask.offset, c.ask.limit),
        "wittyplay.storeEmulators" | "wittyplay.emulatorHost" | "wittyplay.emulatorPrograms" | "wittyplay.emulatorSettings" => {
            let rows = emulators::rows(c, name).await?;
            let refresh_sec = emulators::under_way(&rows).then_some(emulators::AGAIN);
            SourceAnswer { refresh_sec, ..page(rows, c.ask.offset, c.ask.limit) }
        }
        "wittyplay.customCores" | "wittyplay.stagedCore" | "wittyplay.customConsoles" => {
            page(custom::rows(c, name).await?, c.ask.offset, c.ask.limit)
        }
        "wittyplay.consoleLinks" => page(consoles::links(c).await, c.ask.offset, c.ask.limit),
        "wittyplay.playSettings" => page(options::settings(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.coreOptions" => page(options::core(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.controllerProfiles" => page(profiles::profiles(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.profileButtons" => page(profiles::buttons(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.gameFacts" | "wittyplay.gameHow" | "wittyplay.gameVersions" | "wittyplay.gameLinks" => {
            page(game::rows(c, name).await?, c.ask.offset, c.ask.limit)
        }
        "wittyplay.review" => review::review(c).await?,
        "wittyplay.reviewFile" => page(review::review_file(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.matches" => page(review::matches(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.looks" => page(looks::rows(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.file" => page(file::file(c).await?, c.ask.offset, c.ask.limit),
        "wittyplay.convert" => file::convert(c).await?,
        _ if STORE.contains(&name) => page(store::rows(c, name).await?, c.ask.offset, c.ask.limit),
        _ => page(online::rows(c, name).await?, c.ask.offset, c.ask.limit),
    };
    if !answer.items.is_empty() || c.ask.offset > 0 {
        return Ok(answer);
    }
    // While a first scan runs, a list of games says how far it has got.
    Ok(match name {
        "wittyplay.recent" | "wittyplay.collections" => page(scanning_cards(c, "").await?, 0, c.ask.limit),
        "wittyplay.library" if c.ask.str("show").is_empty() && c.ask.str("console").is_empty() => {
            page(scanning_cards(c, &c.ask.str("library")).await?, 0, c.ask.limit)
        }
        _ => answer,
    })
}
