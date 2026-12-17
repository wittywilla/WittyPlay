//! WittyPlay's knowledge of games: what they're called, what they are, who made them, how they were
//! rated and what they look like (`gamemeta`), and the logos of consoles and studios (`gamelogos`,
//! module [`logos`]).
//!
//! A [`Source`] is one place to ask. Sources only answer questions: they don't touch the library, and
//! they hold no secrets beyond the ones they were built with. Everything a source says comes from
//! outside, so it is checked here: answers are size-limited and parsed into plain fields, text is
//! stripped of markup, and addresses are only ever web addresses.
//!
//! All network access goes through the [`Http`] trait.

pub mod ages;
pub mod client;
pub mod ctx;
pub mod error;
pub mod gopath;
pub mod hooks;
pub mod http;
pub mod identify;
pub mod igdb;
pub(crate) mod lazy;
pub mod libretro;
pub mod logos;
pub mod merge;
pub mod names;
pub mod platforms;
pub mod rahash;
pub mod rawg;
pub mod rdb;
pub mod retroachievements;
pub mod screenscraper;
pub mod tgdb;
pub mod types;
pub mod wikidata;

pub use ctx::Ctx;
pub use error::{Error, RateLimited, Result};
pub use http::{Http, Request, Response};
pub use types::*;

#[cfg(test)]
mod tests;
