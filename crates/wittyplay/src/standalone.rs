// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The standalone emulators set up to play a console (Go's api/consoles.go "standalone emulators"
//! part and the `rpc.Offer` type). What is set up is the Docker group's to know: it plugs in an
//! [`OfferSource`]. With none plugged in, or with the backend off, nothing is offered, as in Go.

use serde::Serialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use wittyplay_core::consoles::Console;

/// An emulator that could play a game, for the game's page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Offer {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its version; empty for one installed by hand whose version isn't known.
    pub version: String,
    /// How it is shown.
    pub stream: String,
    /// It is experimental.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub experimental: bool,
    /// It needs firmware of the owner's own.
    #[serde(rename = "needsBios", skip_serializing_if = "std::ops::Not::not")]
    pub needs_bios: bool,
    /// It is set up and ready here.
    pub ready: bool,
    /// Why it isn't ready.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// A future that doesn't borrow its caller.
pub type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What lists the emulators set up here (Go's `rpc.Docker.Offers` and `ConsoleOffers`).
pub trait OfferSource: Send + Sync {
    /// The emulators set up to play one console's games; empty with the backend off.
    fn offers<'a>(&'a self, console: &'a str, system_dir: &'a Path) -> Boxed<'a, Vec<Offer>>;
    /// [`OfferSource::offers`] for every console an emulator plays, those with none left out.
    fn console_offers<'a>(&'a self, system_dir: &'a Path) -> Boxed<'a, BTreeMap<String, Vec<Offer>>>;
}

/// How long the offers for every console are kept.
pub const STANDALONE_TTL: Duration = Duration::from_secs(5);

/// The offers for every console.
type OfferMap = BTreeMap<String, Vec<Offer>>;

/// Keeps which emulators are set up for each console for a few seconds.
#[derive(Default)]
pub struct Offers {
    source: Mutex<Option<Arc<dyn OfferSource>>>,
    last: Mutex<Option<(Instant, Arc<OfferMap>)>>,
}

impl Offers {
    /// Plugs in what knows the emulators.
    pub fn set_source(&self, s: Arc<dyn OfferSource>) {
        *self.source.lock().unwrap_or_else(PoisonError::into_inner) = Some(s);
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn source(&self) -> Option<Arc<dyn OfferSource>> {
        self.source.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The emulators set up for each console here; empty with them off.
    pub async fn console_offers(&self, system_dir: &Path) -> Arc<BTreeMap<String, Vec<Offer>>> {
        if let Some((at, v)) = &*self.last.lock().unwrap_or_else(PoisonError::into_inner)
            && at.elapsed() < STANDALONE_TTL
        {
            return v.clone();
        }
        let got = match self.source() {
            Some(s) => tokio::time::timeout(Duration::from_secs(10), s.console_offers(system_dir)).await.unwrap_or_default(),
            None => BTreeMap::new(),
        };
        let got = Arc::new(got);
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), got.clone()));
        got
    }

    /// The emulators set up to play one console's games here.
    pub async fn for_console(&self, console: &str, system_dir: &Path) -> Vec<Offer> {
        match self.source() {
            Some(s) => tokio::time::timeout(Duration::from_secs(10), s.offers(console, system_dir)).await.unwrap_or_default(),
            None => Vec::new(),
        }
    }
}

/// The first emulator ready to play a console here, or `None`.
pub fn ready_emulator(offers: &[Offer]) -> Option<&Offer> {
    offers.iter().find(|o| o.ready)
}

/// Says what a console with no core needs, when nothing is set up to play it.
pub fn standalone_words(c: &Console, offers: &[Offer]) -> String {
    if let Some(o) = offers.iter().find(|o| !o.why.is_empty()) {
        return o.why.clone();
    }
    if c.emulators.is_empty() {
        return format!(
            "{} games play in an emulator program you install yourself. An administrator can add one in Settings, Standalone emulators, Your own emulator programs.",
            c.name
        );
    }
    if c.id == "switch" || c.id == "switch2" {
        return format!(
            "{} games play in an emulator this server never downloads: an administrator installs it from its own project and adds it in Settings, Standalone emulators, with keys and firmware from their own console.",
            c.name
        );
    }
    format!("{} games play in a standalone emulator. An administrator can install one in Settings, Standalone emulators.", c.name)
}
