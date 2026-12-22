//! What a source is asked and what it answers. Sources only answer questions: they don't touch the
//! library, and they hold no secrets beyond the ones they were built with.

use serde::{Deserialize, Serialize};

use crate::ctx::Ctx;
use crate::error::Result;

/// A checksum names one exact file.
pub const METHOD_CHECKSUM: &str = "checksum";
/// A serial names one exact disc.
pub const METHOD_SERIAL: &str = "serial";
/// A name match.
pub const METHOD_NAME: &str = "name";
/// Someone chose it.
pub const METHOD_MANUAL: &str = "manual";

/// The least a name match needs to be used without asking. A wrong game's cover is worse than no
/// cover.
pub const ACCEPT_SCORE: i32 = 85;

fn is_zero_i32(n: &i32) -> bool {
    *n == 0
}
fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

/// What's known about a game file before asking.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// The console's id.
    pub console: String,
    /// The cleaned name.
    pub title: String,
    /// What cleaning took off: regions, revisions.
    pub tags: String,
    /// CRC-32s of the game's files, best guess first.
    pub crcs: Vec<u32>,
    /// Those of other versions in the same archive. They come after the name when asking, as
    /// they're not what's actually being played.
    pub alt_crcs: Vec<u32>,
    /// The size of the first file those CRCs came from.
    pub size: i64,
    /// A disc's product code, such as SLUS-00594.
    pub serial: String,
    /// What the file's own header calls the game, if it says. It's in capitals and often cut
    /// short, so it's worth less than a checksum and more than the name someone gave the file.
    pub header_title: String,
}

/// One rating out of 100, from one reviewer or the source's own users.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Score {
    /// Who gave the score, such as IGDB or Famitsu.
    pub source: String,
    /// `critic` or `user`.
    pub kind: String,
    /// Out of 100.
    pub value: f64,
    /// How many votes, if known.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub votes: i32,
    /// Where to read it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}

/// One rating board's verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgeRating {
    /// ESRB, PEGI, CERO, USK, ACB, GRAC, ClassInd, ELSPA.
    pub system: String,
    /// As the board writes it: T, 12, B.
    pub value: String,
    /// The youngest age it's meant for, none if the board hasn't decided.
    pub age: Option<i32>,
}

/// One picture. `ref_` is a web address, or a source's own reference (see
/// [`Source::referrer`]). It may be private to the server, so it's never sent to a browser.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtRef {
    /// The address or reference.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// `screenshot`, `title`, `artwork` or `logo` (the game's name drawn as its logo, on a clear
    /// background).
    pub kind: String,
}

/// What one source says about one game. Every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Info {
    /// The source's own id for the game.
    pub id: String,
    /// The game's name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The game's name in its own script, when the source knows it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub native: String,
    /// The English release's name, when the source knows it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub english: String,
    /// Regions and revisions.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tags: String,
    /// A description.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// YYYY, YYYY-MM or YYYY-MM-DD.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub released: String,
    /// Who made it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub developer: String,
    /// Who published it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub publisher: String,
    /// Its genres.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    /// The most who can play at once.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub players: i32,
    /// The series it belongs to.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub franchise: String,
    /// A cover.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub poster: String,
    /// A background picture.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub backdrop: String,
    /// More covers, to try if the first can't be fetched.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more_posters: Vec<String>,
    /// More backdrops, to try if the first can't be fetched.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more_backdrops: Vec<String>,
    /// Other pictures.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub art: Vec<ArtRef>,
    /// Ratings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scores: Vec<Score>,
    /// Age ratings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ages: Vec<AgeRating>,
    /// The game's page at the source.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// How the match was made.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub method: String,
    /// How sure the source is that this is the right game.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub confidence: i32,
}

/// One possible game in a search, for someone to choose from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Candidate {
    /// Which source found it.
    pub source: String,
    /// The source's id for it.
    pub id: String,
    /// Its name.
    pub title: String,
    /// The year it came out.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub year: i32,
    /// The console, if the source says.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub console: String,
    /// A cover.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub poster: String,
    /// How alike its name is, from 0 to 100.
    pub score: i32,
}

/// One thing the owner has to type in for a source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyField {
    /// The server setting that holds it.
    pub setting: String,
    /// What to call it.
    pub label: String,
    /// A hint on what to type.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hint: String,
}

/// Describes a source in words, for the setup wizard, Settings and the apps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct About {
    /// Its id.
    pub id: String,
    /// Its name as its terms ask for it to be credited.
    pub name: String,
    /// Its site.
    pub site: String,
    /// One line on what this source is good for.
    pub why: String,
    /// What it can provide.
    pub gives: Vec<String>,
    /// What it needs. None: it works straight away.
    pub fields: Vec<KeyField>,
    /// Where to get a key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key_url: String,
    /// What a key costs.
    pub cost: String,
    /// How to get a key.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    /// How much it may be asked, in words.
    pub limit: String,
    /// What leaves this server when it's asked.
    pub sends: String,
    /// The attribution its terms ask for, shown with its data.
    pub credit: String,
    /// The licence of its data, in a few words.
    pub license: String,
    /// Why it can't be used on this build, if it can't.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unavailable: String,
}

/// A monthly or daily allowance a source keeps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowance {
    /// How many requests to spend per period, leaving a margin. 0: nothing to keep track of.
    pub n: i64,
    /// `month` or `day`.
    pub period: &'static str,
}

/// One place to ask about games.
pub trait Source: Send + Sync {
    /// Describes the source.
    fn about(&self) -> About;
    /// Finds the game a file is. `NotFound` when it doesn't know it.
    fn lookup(&self, ctx: &Ctx, q: &Query) -> Result<Info>;
    /// Lists games that might be meant, best first.
    fn search(&self, ctx: &Ctx, console: &str, title: &str) -> Result<Vec<Candidate>>;
    /// Gets one game by the source's own id.
    fn fetch(&self, ctx: &Ctx, console: &str, id: &str) -> Result<Info>;
    /// Says whether the source can be used, trying its key if it has one.
    fn test(&self, ctx: &Ctx) -> Result<String>;

    /// A source that does better asked in bulk: it's told a batch of games before they're looked
    /// up one at a time, and can fetch them all in a few requests.
    fn prepare(&self, _ctx: &Ctx, _console: &str, _qs: &[Query]) -> Result<()> {
        Ok(())
    }
    /// Says whether this source takes [`Source::prepare`].
    fn is_preparer(&self) -> bool {
        false
    }
    /// A source whose pictures can't be stored as plain addresses, because fetching them takes
    /// credentials: turns its reference into an address to fetch.
    fn picture_url(&self, _ref: &str) -> Option<Result<String>> {
        None
    }
    /// A source with a monthly or daily allowance. Local work and requests that didn't count
    /// don't spend.
    fn allowance(&self) -> Option<Allowance> {
        None
    }
    /// Gives a metered source a way to count what it spends.
    fn set_meter(&self, _spend: Option<crate::client::Meter>) {}
    /// A source tight enough on requests that it's only asked when something is still missing.
    fn gaps_only(&self) -> bool {
        false
    }
    /// A source that isn't asked about games during lookups: it's listed with the others, for its
    /// key and its switch, and serves something else.
    fn sidecar(&self) -> bool {
        false
    }
}

/// Says whether a list already has a picture of this kind.
pub fn has_art(art: &[ArtRef], kind: &str) -> bool {
    art.iter().any(|a| a.kind == kind)
}

#[allow(dead_code)]
pub(crate) fn zero_u32(n: &u32) -> bool {
    is_zero_u32(n)
}
