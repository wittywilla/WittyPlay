//! The parts version 2 added: a game's own details, identity, play choices, cheats and notes.
//! Every struct keeps the fields it doesn't know (`unknown`) and writes them back after the
//! known ones, so a file made by a newer program loses nothing passing through this one.

use crate::artwork::Artwork;
use crate::util::{is_default, nn};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// The fields of an object this version doesn't know, as they were.
pub type Unknown = BTreeMap<String, Value>;

/// About is everything a game's own file says about the game. Every part is optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    /// The game's facts.
    #[serde(default, skip_serializing_if = "is_default")]
    pub details: Option<Details>,
    /// Which dump the file was made for.
    #[serde(default, skip_serializing_if = "is_default")]
    pub identity: Option<Identity>,
    /// A picture in the archive for each role (`ARTWORK_ROLES`).
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub artwork: Artwork,
    /// Screenshots, a list of their own.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub screenshots: Vec<String>,
    /// How the game is best played.
    #[serde(default, skip_serializing_if = "is_default")]
    pub play: Option<Play>,
    /// Cheat codes.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub cheats: Vec<Cheat>,
    /// Notes about the game's saves.
    #[serde(default, skip_serializing_if = "is_default")]
    pub saves: Option<Saves>,
    /// Free notes.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub notes: String,
    /// Fields this version doesn't know.
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// A game's facts, which replace what WittyPlay's sources found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)] // each field is the JSON key of the same name
pub struct Details {
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub title: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub sort_title: String,
    /// The title in its own script.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub original_title: String,
    /// A console id, as WittyPlay names them ("snes", "ps1").
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub console: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub year: Option<i64>,
    /// YYYY-MM-DD, YYYY-MM or YYYY.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub release_date: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub overview: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub genres: Vec<String>,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub tags: Vec<String>,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub developer: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub publisher: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub series: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub players: Option<Players>,
    /// A score out of 10.
    #[serde(default, skip_serializing_if = "is_default")]
    pub rating: Option<f64>,
    /// A rating per board: {"ESRB": "E", "PEGI": "3"}.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub age_ratings: BTreeMap<String, String>,
    /// Where this release is from, as dump names say it.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub regions: Vec<String>,
    /// Languages the game itself can be played in, as language tags.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub languages: Vec<String>,
    /// The game's id in other catalogues, by a plain name of the catalogue.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub external_ids: BTreeMap<String, String>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// How many can play, and how.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub struct Players {
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub min: i64,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub max: i64,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub coop: bool,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub versus: bool,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub online: bool,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// Which dump a file was made for: a file made for another region or dump is flagged and not
/// applied (see `identity`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Identity {
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub file_name: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub size: i64,
    /// 8 hex digits.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub crc32: String,
    /// 32 hex digits.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub md5: String,
    /// 40 hex digits.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub sha1: String,
    /// A disc's or cartridge's product code: SLUS-00594.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub serial: String,
    /// The parts of a game of more than one file, each identified as the game is.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub files: Vec<FileId>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// Identifies one file of a game of several.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub struct FileId {
    #[serde(default, deserialize_with = "nn")]
    pub name: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub size: i64,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub crc32: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub md5: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub sha1: String,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// The artwork roles.
pub const ARTWORK_ROLES: &[&str] =
    &["boxfront", "boxback", "boxspine", "boxfull", "media", "logo", "marquee", "banner", "titlescreen", "fanart", "snapshot", "icon"];

/// How the game is best played. WittyPlay follows what it can; a person's own choices still
/// come first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Play {
    /// "libretro" or a standalone emulator's id.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub emulator: String,
    /// A core's id, for libretro.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub core: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub core_options: BTreeMap<String, String>,
    /// A shader preset's name.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub shader: String,
    /// "4:3", "8:7", "core", "stretch".
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub aspect_ratio: String,
    #[serde(default, rename = "integerScaling", skip_serializing_if = "is_default")]
    pub integer: Option<bool>,
    /// 0, 90, 180 or 270.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub rotation: i64,
    /// "ntsc" or "pal", for a core that can be told.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub video_standard: String,
    /// Which disc of a set starts, from 1.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub disc: i64,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// One cheat code, given to the core through its cheat interface. Only the characters codes are
/// written in are allowed: a code is only ever read by the core.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub struct Cheat {
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub id: String,
    #[serde(default, deserialize_with = "nn")]
    pub label: String,
    #[serde(default, deserialize_with = "nn")]
    pub code: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub enabled: bool,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// Notes about the game's saves: never the saves themselves, which are a person's own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(missing_docs)]
pub struct Saves {
    /// "battery", "memorycard", "password", "none".
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub kind: String,
    /// "shared" (one card for every game) or "game" (a card of its own).
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub memory_card: String,
    /// Blocks a memory card save takes.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub blocks: i64,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub notes: String,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// Who made the file, when, and with what.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub struct Authorship {
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub author: String,
    /// RFC 3339.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub created: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub updated: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub tool: Option<Tool>,
    /// An SPDX id, such as CC-BY-4.0.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub license: String,
    /// Where the details came from, in words.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub source: String,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// The program that wrote the file last.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub struct Tool {
    #[serde(default, deserialize_with = "nn")]
    pub name: String,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub version: String,
    #[serde(flatten)]
    pub unknown: Unknown,
}

/// A file's text in one language. Anything left out stays as the file has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub struct Translation {
    #[serde(default, skip_serializing_if = "is_default")]
    pub details: Option<Details>,
    /// A cheat's label, by its id.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub cheats: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub notes: String,
    /// The saves' notes.
    #[serde(default, deserialize_with = "nn", skip_serializing_if = "is_default")]
    pub saves: String,
    #[serde(flatten)]
    pub unknown: Unknown,
}
