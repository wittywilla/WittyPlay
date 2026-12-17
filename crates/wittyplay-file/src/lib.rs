//! Reads and writes `.wittyplay` files, an open format for games. Version 1 is a small JSON file
//! that says how games are pictured in WittyPlay (box art fitted or filled, or drawn in a
//! cartridge or case, which case, and what goes on its label), for everything, per console and per
//! game. Version 2 adds controls (`controls`) and makes a `.wittyplay` a game's own shareable file:
//! its details, pictures, the dump it was made for, how it is played, cheats and notes on its
//! saves, in a ZIP archive with `manifest.json` (`model`, `archive`). The format's open
//! specification is `docs/specs/wittyplay-file.md` (CC0) with its JSON Schema beside it.
//!
//! A reader keeps what it doesn't know: unknown fields, at any level, are carried through a read
//! and a write unchanged, so a file made by a newer program loses nothing passing through an older
//! one.

mod archive;
mod artwork;
mod check;
mod controls;
mod identity;
mod imagehdr;
mod lang;
mod model;
mod rfc3339;
mod util;

pub use archive::*;
pub use artwork::*;
pub use check::{
    Error, MAX_CHEAT_CODE, MAX_CHEAT_COUNT, MAX_CORE_OPTIONS, MAX_LIST_ITEMS, MAX_LONG_TEXT, MAX_SCREENSHOTS, MAX_SHORT_TEXT, Problem,
};
pub use controls::*;
pub use identity::*;
pub use lang::MAX_TRANSLATIONS;
pub use model::*;

use check::msg;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::Read;
use util::{is_case_id, is_console_id};

/// The newest version this reader understands; a file says its version in its "wittyplay" field.
/// Writers write the lowest version that holds what they write (`Doc::min_version`).
pub const VERSION: i64 = 2;
/// The file extension.
pub const EXT: &str = ".wittyplay";
/// The registered-style media type.
pub const MEDIA_TYPE: &str = "application/vnd.wittyplay+json";
/// The largest bare JSON file read, and the largest manifest in an archive, in bytes.
pub const MAX_SIZE: usize = 1 << 20;
/// The most games one file holds.
pub const MAX_GAMES: usize = 2000;
/// The most consoles one file holds.
pub const MAX_CONSOLES: usize = 200;
/// The longest name, in characters.
pub const MAX_NAME: usize = 200;
/// The longest text, in characters.
pub const MAX_TEXT: usize = 1000;

/// Picture value: the whole box art, over a blurred, dimmed copy of itself.
pub const PICTURE_FITTED: &str = "fitted";
/// Picture value: the box art fills the tile, cropped to it.
pub const PICTURE_FILLED: &str = "filled";
/// Picture value: drawn in a cartridge, disc case or the like.
pub const PICTURE_CASE: &str = "case";
/// Label value: the box art goes on a case's label.
pub const LABEL_BOX_ART: &str = "boxart";
/// Label value: the logo goes on a case's label.
pub const LABEL_LOGO: &str = "logo";
/// Label value: the title goes on a case's label.
pub const LABEL_TITLE: &str = "title";
/// Lets the console decide the case.
pub const CASE_AUTO: &str = "auto";

/// The case drawings this version names. A file may name another (a newer program's); a reader
/// that doesn't know it draws the console's own.
pub const CASE_STYLES: &[&str] = &[
    "cart-nes",
    "cart-atari",
    "cart-super",
    "cart-64",
    "cart-mega",
    "cart-pocket",
    "cart-advance",
    "card-slim",
    "card-hu",
    "cart-nes-angled",
    "cart-atari-angled",
    "cart-super-angled",
    "cart-64-angled",
    "cart-mega-angled",
    "cart-pocket-angled",
    "cart-advance-angled",
    "card-slim-angled",
    "box-cart",
    "box-cart-wide",
    "box-small",
    "box-big",
    "case-clamshell",
    "case-card",
    "case-jewel",
    "case-keep",
    "case-keep-angled",
    "case-blu",
    "case-blu-angled",
    "case-mini",
    "disc-bare",
    "disc-gd",
    "disc-mini",
    "umd-bare",
    "case-umd",
    "disk-floppy",
    "disk-525",
    "tape-cassette",
    "case-tape",
    "arcade-marquee",
    "arcade-pcb",
    "digital-tile",
    "generic-box",
    "cart-nes-gold",
    "cart-nes-gold-angled",
    "cart-nes-dark",
    "cart-nes-dark-angled",
    "cart-nes-clear",
    "cart-nes-clear-angled",
    "cart-atari-wood",
    "cart-atari-wood-angled",
    "cart-atari-gold",
    "cart-atari-gold-angled",
    "cart-atari-clear",
    "cart-atari-clear-angled",
    "cart-super-gold",
    "cart-super-gold-angled",
    "cart-super-dark",
    "cart-super-dark-angled",
    "cart-super-clear",
    "cart-super-clear-angled",
    "cart-64-gold",
    "cart-64-gold-angled",
    "cart-64-red",
    "cart-64-red-angled",
    "cart-64-blue",
    "cart-64-blue-angled",
    "cart-64-clear",
    "cart-64-clear-angled",
    "cart-mega-gold",
    "cart-mega-gold-angled",
    "cart-mega-red",
    "cart-mega-red-angled",
    "cart-mega-clear",
    "cart-mega-clear-angled",
    "cart-pocket-red",
    "cart-pocket-red-angled",
    "cart-pocket-blue",
    "cart-pocket-blue-angled",
    "cart-pocket-green",
    "cart-pocket-green-angled",
    "cart-pocket-gold",
    "cart-pocket-gold-angled",
    "cart-pocket-clear",
    "cart-pocket-clear-angled",
    "cart-advance-clear",
    "cart-advance-clear-angled",
    "cart-advance-gold",
    "cart-advance-gold-angled",
    "cart-advance-blue",
    "cart-advance-blue-angled",
    "card-slim-red",
    "card-slim-red-angled",
    "card-slim-blue",
    "card-slim-blue-angled",
    "card-slim-green",
    "card-slim-green-angled",
    "card-slim-white",
    "card-slim-white-angled",
    "case-jewel-angled",
    "case-jewel-white",
    "case-jewel-white-angled",
    "case-jewel-clear",
    "case-jewel-clear-angled",
    "case-keep-white",
    "case-keep-white-angled",
    "case-keep-green",
    "case-keep-green-angled",
    "case-keep-blue",
    "case-keep-blue-angled",
    "case-keep-red",
    "case-keep-red-angled",
    "case-blu-dark",
    "case-blu-dark-angled",
    "case-blu-white",
    "case-blu-white-angled",
    "case-blu-green",
    "case-blu-green-angled",
    "case-mini-angled",
    "case-mini-white",
    "case-mini-white-angled",
    "case-mini-dark",
    "case-mini-dark-angled",
    "case-clamshell-angled",
    "case-clamshell-white",
    "case-clamshell-white-angled",
    "case-clamshell-clear",
    "case-clamshell-clear-angled",
    "case-card-angled",
    "case-card-dark",
    "case-card-dark-angled",
    "case-card-red",
    "case-card-red-angled",
    "case-card-blue",
    "case-card-blue-angled",
    "case-umd-angled",
    "case-umd-dark",
    "case-umd-dark-angled",
    "case-umd-blue",
    "case-umd-blue-angled",
    "case-tape-angled",
    "case-tape-white",
    "case-tape-white-angled",
    "case-tape-dark",
    "case-tape-dark-angled",
    "box-tall",
    "box-flip",
    "box-cart-white",
    "box-cart-dark",
    "box-cart-wide-white",
    "box-cart-wide-dark",
    "box-small-white",
    "box-small-dark",
    "box-big-white",
    "box-big-dark",
    "box-tall-white",
    "box-tall-dark",
    "box-flip-white",
    "box-flip-dark",
    "card-hu-dark",
    "card-hu-gold",
    "card-hu-blue",
    "disc-bd",
    "disc-dark",
    "disc-mini-dark",
    "disc-sleeve",
    "disc-sleeve-gd",
    "umd-bare-angled",
    "umd-bare-clear",
    "umd-bare-blue",
    "disk-floppy-blue",
    "disk-floppy-red",
    "disk-floppy-green",
    "disk-floppy-white",
    "disk-525-blue",
    "disk-525-red",
    "disk-525-clear",
    "tape-cassette-angled",
    "tape-cassette-white",
    "tape-cassette-dark",
    "tape-cassette-clear",
    "arcade-cabinet",
    "arcade-cabinet-angled",
    "arcade-cabinet-red",
    "arcade-cabinet-blue",
    "arcade-marquee-red",
    "arcade-marquee-blue",
    "arcade-marquee-green",
    "digital-poster",
    "digital-banner",
    "digital-window",
    "digital-tile-red",
    "digital-tile-blue",
    "digital-tile-green",
    "digital-tile-gold",
    "digital-tile-dark",
];

/// The kinds of medium games came on, each with its own case styles: a look's "cases" chooses a
/// style per medium.
pub const MEDIA: &[&str] = &[
    "cart-8bit",
    "cart-early",
    "cart-16bit",
    "cart-mega",
    "cart-64",
    "cart-pocket",
    "cart-advance",
    "card",
    "hucard",
    "cd",
    "gd",
    "dvd",
    "bluray",
    "minidisc",
    "umd",
    "floppy35",
    "floppy525",
    "tape",
    "arcade",
    "digital",
    "other",
];

/// Holds the fields a reader didn't know, as they were.
pub type Extra = BTreeMap<String, Value>;

/// Pulls one field out of an object. `Ok(None)` when it's missing or `null`.
fn take<T: DeserializeOwned>(f: &mut Map<String, Value>, key: &str) -> Result<Option<T>, Error> {
    match f.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v).map(Some).map_err(|_| msg(format!("\"{key}\" has the wrong type"))),
    }
}

/// Like `take`, but says where in the part decoding failed.
fn take_explained<T: DeserializeOwned>(f: &mut Map<String, Value>, key: &str) -> Result<Option<T>, Error> {
    match f.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match serde_path_to_error::deserialize::<_, T>(v) {
            Ok(t) => Ok(Some(t)),
            Err(e) => {
                let path = e.path().to_string();
                let inner = e.inner().to_string();
                if path != "." && (inner.starts_with("invalid type") || inner.starts_with("invalid value")) {
                    Err(check::refuse(key, format!("{path} has the wrong kind of value")))
                } else {
                    Err(check::refuse(key, format!("can't be read: {inner}")))
                }
            }
        },
    }
}

fn rest(f: Map<String, Value>) -> Extra {
    f.into_iter().collect()
}

fn object_of<'de, D: Deserializer<'de>>(d: D, what: &str) -> Result<Map<String, Value>, D::Error> {
    match Value::deserialize(d)? {
        Value::Object(o) => Ok(o),
        _ => Err(serde::de::Error::custom(what.to_string())),
    }
}

fn put(m: &mut BTreeMap<String, Value>, k: &str, v: &str) {
    if !v.is_empty() {
        m.insert(k.to_string(), Value::String(v.to_string()));
    }
}

/// Is how pictures are shown at one level. Every field is optional: an empty one is decided by
/// the level above.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    /// "fitted", "filled" or "case".
    pub picture: String,
    /// A case style id.
    pub case: String,
    /// "boxart", "logo" or "title".
    pub label: String,
    /// A case style per kind of medium (`MEDIA`), for every game of that medium the look covers.
    pub cases: BTreeMap<String, String>,
    /// Fields this version doesn't know.
    pub extra: Extra,
}

impl Look {
    /// Says nothing is set.
    pub fn is_empty(&self) -> bool {
        self.picture.is_empty() && self.case.is_empty() && self.label.is_empty() && self.cases.is_empty() && self.extra.is_empty()
    }

    /// `self` with every field it leaves empty taken from `under`.
    pub fn over(mut self, under: &Look) -> Look {
        if self.picture.is_empty() {
            self.picture = under.picture.clone();
        }
        if self.case.is_empty() {
            self.case = under.case.clone();
        }
        if self.label.is_empty() {
            self.label = under.label.clone();
        }
        if !under.cases.is_empty() {
            let mut merged = under.cases.clone();
            merged.extend(std::mem::take(&mut self.cases));
            self.cases = merged;
        }
        self
    }

    fn fields(&self) -> BTreeMap<String, Value> {
        let mut out: BTreeMap<String, Value> = self.extra.clone();
        put(&mut out, "picture", &self.picture);
        put(&mut out, "case", &self.case);
        put(&mut out, "label", &self.label);
        if !self.cases.is_empty() {
            out.insert("cases".into(), serde_json::to_value(&self.cases).unwrap_or(Value::Null));
        }
        out
    }

    pub(crate) fn check(&self, w: &str) -> Result<(), Error> {
        if !self.picture.is_empty() && ![PICTURE_FITTED, PICTURE_FILLED, PICTURE_CASE].contains(&self.picture.as_str()) {
            return Err(msg(format!(r#"{w}: "picture" is fitted, filled or case"#)));
        }
        if !self.label.is_empty() && ![LABEL_BOX_ART, LABEL_LOGO, LABEL_TITLE].contains(&self.label.as_str()) {
            return Err(msg(format!(r#"{w}: "label" is boxart, logo or title"#)));
        }
        if !self.case.is_empty() && !is_case_id(&self.case) {
            return Err(msg(format!(r#"{w}: "case" is a case style id"#)));
        }
        if self.cases.len() > 64 {
            return Err(msg(format!(r#"{w}: "cases" names at most 64 media"#)));
        }
        for (media, style) in &self.cases {
            if !is_case_id(media) || !is_case_id(style) {
                return Err(msg(format!(r#"{w}: "cases" maps a medium id to a case style id"#)));
            }
        }
        Ok(())
    }

    fn from_map(mut f: Map<String, Value>) -> Result<Look, Error> {
        Ok(Look {
            picture: take(&mut f, "picture")?.unwrap_or_default(),
            case: take(&mut f, "case")?.unwrap_or_default(),
            label: take(&mut f, "label")?.unwrap_or_default(),
            cases: take(&mut f, "cases")?.unwrap_or_default(),
            extra: rest(f),
        })
    }
}

impl<'de> Deserialize<'de> for Look {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Look::from_map(object_of(d, "a look is an object")?).map_err(serde::de::Error::custom)
    }
}

impl Serialize for Look {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.fields().serialize(s)
    }
}

/// Says which game an entry is for. `item` is a server's own id, meaningful only on the server
/// that wrote it; `file` a ROM's file name; `title` and `console` a game's name on a console.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Match {
    /// A server's own id.
    pub item: i64,
    /// A ROM's file name.
    pub file: String,
    /// A game's title.
    pub title: String,
    /// A console id.
    pub console: String,
    /// Fields this version doesn't know.
    pub extra: Extra,
}

impl Match {
    pub(crate) fn check(&self, w: &str) -> Result<(), Error> {
        if self.item == 0 && self.file.is_empty() && self.title.is_empty() {
            return Err(msg(format!(r#"{w}: "match" names an item, a file or a title"#)));
        }
        if self.item < 0 {
            return Err(msg(format!(r#"{w}: "item" is a positive number"#)));
        }
        if self.file.contains(['/', '\\']) || self.file == "." || self.file == ".." {
            return Err(msg(format!(r#"{w}: "file" is a file name, without a folder"#)));
        }
        if self.file.chars().count() > MAX_NAME || self.title.chars().count() > MAX_NAME {
            return Err(msg(format!("{w}: a name is at most {MAX_NAME} characters")));
        }
        if !self.console.is_empty() && !is_console_id(&self.console) {
            return Err(msg(format!(r#"{w}: "console" is a console id"#)));
        }
        Ok(())
    }

    /// Says the entry is for this game: every field it gives agrees.
    pub fn matches(&self, item: i64, console: &str, file: &str, title: &str) -> bool {
        if self.item == 0 && self.file.is_empty() && self.title.is_empty() {
            return false;
        }
        if self.item != 0 && self.item != item {
            return false;
        }
        if !self.file.is_empty() && self.file.to_lowercase() != file.to_lowercase() {
            return false;
        }
        if !self.title.is_empty() && self.title.trim().to_lowercase() != title.trim().to_lowercase() {
            return false;
        }
        self.console.is_empty() || self.console == console
    }

    fn from_map(mut f: Map<String, Value>) -> Result<Match, Error> {
        Ok(Match {
            item: take(&mut f, "item")?.unwrap_or_default(),
            file: take(&mut f, "file")?.unwrap_or_default(),
            title: take(&mut f, "title")?.unwrap_or_default(),
            console: take(&mut f, "console")?.unwrap_or_default(),
            extra: rest(f),
        })
    }
}

impl<'de> Deserialize<'de> for Match {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Match::from_map(object_of(d, r#""match" is an object"#)?).map_err(serde::de::Error::custom)
    }
}

impl Serialize for Match {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut out: BTreeMap<String, Value> = self.extra.clone();
        if self.item != 0 {
            out.insert("item".into(), self.item.into());
        }
        put(&mut out, "file", &self.file);
        put(&mut out, "title", &self.title);
        put(&mut out, "console", &self.console);
        out.serialize(s)
    }
}

/// One game's look.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Game {
    /// Which game.
    pub match_: Match,
    /// How it is pictured.
    pub look: Look,
}

impl<'de> Deserialize<'de> for Game {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut f = object_of(d, "a game is an object")?;
        let raw = f.remove("match").ok_or_else(|| serde::de::Error::custom(r#"a game has a "match""#))?;
        let match_ = serde_json::from_value(raw).map_err(serde::de::Error::custom)?;
        let look = Look::from_map(f).map_err(serde::de::Error::custom)?;
        Ok(Game { match_, look })
    }
}

impl Serialize for Game {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut out = self.look.fields();
        out.insert("match".into(), serde_json::to_value(&self.match_).unwrap_or(Value::Null));
        out.serialize(s)
    }
}

/// A whole file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Doc {
    /// The file's "wittyplay" version.
    pub version: i64,
    /// The file's name.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// The program that made it.
    pub generator: String,
    /// The look for everything.
    pub default: Option<Look>,
    /// The look per console id.
    pub consoles: BTreeMap<String, Look>,
    /// The look of single games.
    pub games: Vec<Game>,
    /// Version 2. How games are played, by default and per console.
    pub controls: Option<Controls>,
    /// Version 2. Everything about the one game a game's own file is for.
    pub game: Option<About>,
    /// Version 2. Who made the file.
    pub authorship: Option<Authorship>,
    /// Version 2. The language its text is in.
    pub language: String,
    /// Version 2. Its text in other languages.
    pub translations: BTreeMap<String, Option<Translation>>,
    /// Version 2. Anything a program wants kept, under a name of its own ("tool.key").
    pub extensions: BTreeMap<String, Value>,
    /// Fields this version doesn't know.
    pub extra: Extra,
    /// An archive's other members by name ("images/boxfront.png"), checked.
    pub files: BTreeMap<String, Vec<u8>>,
    /// The version the file said when it was parsed: a write never says a lower one.
    read: i64,
}

impl Doc {
    /// An empty document of the given version (its fields are all public to set).
    pub fn new(version: i64) -> Doc {
        Doc { version, ..Doc::default() }
    }

    /// Reads one file from `r`, archive or bare JSON, refusing anything over `MAX_FILE`.
    pub fn read(r: &mut impl Read) -> Result<Doc, Error> {
        let mut b = Vec::new();
        r.take(MAX_FILE as u64 + 1).read_to_end(&mut b)?;
        Doc::parse(&b)
    }

    /// Reads and checks a file's bytes: an archive (a game's own file, with its pictures) or a
    /// bare JSON file. A file with anything wrong gives an error and no `Doc`; the parts version 2
    /// added are checked all at once, and their problems come as `Error::Problems` listing every
    /// one.
    pub fn parse(b: &[u8]) -> Result<Doc, Error> {
        if is_archive(b) {
            if b.len() > MAX_FILE {
                return Err(Error::TooBig);
            }
            let (man, files) = archive::read_archive(b)?;
            let mut d = Doc::parse_manifest(&man)?;
            d.files = files;
            d.validate()?;
            return Ok(d);
        }
        let d = Doc::parse_manifest(b)?;
        d.validate()?;
        Ok(d)
    }

    /// Reads a bare JSON document without checking it, for a program that will add pictures to it
    /// before writing it (`encode_any` checks it all then).
    pub fn parse_manifest(b: &[u8]) -> Result<Doc, Error> {
        if b.len() > MAX_SIZE {
            return Err(Error::TooBig);
        }
        let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
        if std::str::from_utf8(b).is_err() {
            return Err(msg("a .wittyplay file is UTF-8 text"));
        }
        let top = match serde_json::from_slice::<Value>(b) {
            Ok(Value::Object(o)) => o,
            _ => {
                check_depth(b, 24)?;
                return Err(msg("a .wittyplay file is one JSON object"));
            }
        };
        check_depth(b, 24)?;
        let mut d = Doc::default();
        d.fill_from(top)?;
        Ok(d)
    }

    /// The lowest version that holds what the document says: 1 unless it uses a part version 2
    /// added.
    pub fn min_version(&self) -> i64 {
        if self.controls.is_some()
            || self.game.is_some()
            || self.authorship.is_some()
            || !self.language.is_empty()
            || !self.translations.is_empty()
            || !self.extensions.is_empty()
        {
            2
        } else {
            1
        }
    }

    /// Says the file follows a later version of the format than this package knows. Such a file
    /// is read for what this version knows; everything else is kept and written back as it was.
    pub fn newer(&self) -> bool {
        self.version > VERSION || self.read > VERSION
    }

    /// The version a write says: the lowest that holds the content, but never lower than the
    /// version the file was read at.
    fn write_version(&self) -> i64 {
        let mut v = self.min_version();
        if self.read > v {
            v = self.read;
        }
        if self.version > VERSION && self.version > v {
            v = self.version;
        }
        v
    }

    /// The look a document gives one game: its default, then its console's, then each entry that
    /// matches, a later entry over an earlier one. A file name or title is matched without
    /// regard to case.
    pub fn for_game(&self, item: i64, console: &str, file: &str, title: &str) -> Look {
        let mut out = Look::default();
        for g in self.games.iter().rev() {
            if g.match_.matches(item, console, file, title) {
                out = out.over(&g.look);
            }
        }
        if !console.is_empty()
            && let Some(c) = self.consoles.get(console)
        {
            out = out.over(c);
        }
        if let Some(d) = &self.default {
            out = out.over(d);
        }
        out.extra.clear();
        out
    }

    fn fill_from(&mut self, mut f: Map<String, Value>) -> Result<(), Error> {
        let Some(raw) = f.remove("wittyplay") else {
            return Err(msg(r#"a .wittyplay file starts with "wittyplay": 1"#));
        };
        let n = match &raw {
            Value::Number(n) => match n.as_i64() {
                Some(n) if n <= 1 << 20 => n,
                _ => return Err(msg(r#""wittyplay" is a whole number"#)),
            },
            Value::Null => return Err(msg(r#""wittyplay" is a whole number"#)),
            _ => return Err(msg(r#""wittyplay" is the format's version number"#)),
        };
        if n < 1 {
            return Err(msg(r#""wittyplay" is the format's version, 1 or more"#));
        }
        self.version = n;
        self.read = n;
        self.name = take(&mut f, "name")?.unwrap_or_default();
        self.description = take(&mut f, "description")?.unwrap_or_default();
        self.generator = take(&mut f, "generator")?.unwrap_or_default();
        self.default = take(&mut f, "default")?;
        self.consoles = take(&mut f, "consoles")?.unwrap_or_default();
        self.games = take(&mut f, "games")?.unwrap_or_default();
        self.controls = take_explained(&mut f, "controls")?;
        self.game = take_explained(&mut f, "game")?;
        self.authorship = take_explained(&mut f, "authorship")?;
        self.language = take_explained(&mut f, "language")?.unwrap_or_default();
        self.translations = take_explained(&mut f, "translations")?.unwrap_or_default();
        self.extensions = take_explained(&mut f, "extensions")?.unwrap_or_default();
        self.extra = rest(f);
        Ok(())
    }

    /// The document as JSON, with "wittyplay" first so a person opening it sees what it is, then
    /// every other key in order.
    pub fn to_value(&self) -> Value {
        let mut out: BTreeMap<String, Value> = self.extra.clone();
        let to = |v: &dyn erased::Ser| v.value();
        put(&mut out, "name", &self.name);
        put(&mut out, "description", &self.description);
        put(&mut out, "generator", &self.generator);
        if let Some(d) = &self.default {
            out.insert("default".into(), to(d));
        }
        if !self.consoles.is_empty() {
            out.insert("consoles".into(), to(&self.consoles));
        }
        if !self.games.is_empty() {
            out.insert("games".into(), to(&self.games));
        }
        if let Some(c) = &self.controls {
            out.insert("controls".into(), to(c));
        }
        if let Some(g) = &self.game {
            out.insert("game".into(), to(g));
        }
        if let Some(a) = &self.authorship {
            out.insert("authorship".into(), to(a));
        }
        put(&mut out, "language", &self.language);
        if !self.translations.is_empty() {
            out.insert("translations".into(), to(&self.translations));
        }
        if !self.extensions.is_empty() {
            out.insert("extensions".into(), to(&self.extensions));
        }
        let mut m = Map::new();
        m.insert("wittyplay".into(), self.write_version().into());
        for (k, v) in out {
            m.insert(k, v);
        }
        Value::Object(m)
    }

    /// Writes the document as a file: indented, ending in a new line.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut b = serde_json::to_vec_pretty(&self.to_value()).map_err(|e| msg(e.to_string()))?;
        b.push(b'\n');
        Ok(b)
    }
}

impl Serialize for Doc {
    /// Writes the document with "wittyplay" first.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(s)
    }
}

mod erased {
    use serde::Serialize;
    use serde_json::Value;

    pub trait Ser {
        fn value(&self) -> Value;
    }

    impl<T: Serialize> Ser for T {
        fn value(&self) -> Value {
            serde_json::to_value(self).unwrap_or(Value::Null)
        }
    }
}

/// Refuses JSON nested deeper than `max`.
fn check_depth(b: &[u8], max: usize) -> Result<(), Error> {
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for &c in b {
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
        } else if c == b'{' || c == b'[' {
            depth += 1;
            if depth > max {
                return Err(msg(format!("a .wittyplay file is nested at most {max} deep")));
            }
        } else if (c == b'}' || c == b']') && depth > 0 {
            depth -= 1;
        }
    }
    Ok(())
}

/// Says the case style is one this version draws.
pub fn known_case(id: &str) -> bool {
    CASE_STYLES.contains(&id)
}

#[cfg(test)]
mod tests;
