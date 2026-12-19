//! A game's pictures, by role.

use crate::check::{Error, msg};
use crate::model::ARTWORK_ROLES;
use crate::{Doc, archive};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};

/// How many pictures one artwork role may hold: box art from several regions, a few title
/// screens, several pieces of fan art.
pub const MAX_PICTURES_PER_ROLE: usize = 32;

/// The pictures for one role, the one to show first. In the manifest a role with one picture is
/// written as its name, and with more as a list:
///
/// ```text
/// "artwork": {"boxfront": "images/boxfront.png", "fanart": ["images/fanart.jpg", "images/fanart-2.jpg"]}
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pictures(pub Vec<String>);

impl Deref for Pictures {
    type Target = Vec<String>;
    fn deref(&self) -> &Vec<String> {
        &self.0
    }
}

impl DerefMut for Pictures {
    fn deref_mut(&mut self) -> &mut Vec<String> {
        &mut self.0
    }
}

impl<'de> Deserialize<'de> for Pictures {
    /// Takes a name or a list of names.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        const WRONG: &str = "a picture is a name in the archive, or a list of them";
        match Value::deserialize(d)? {
            Value::String(s) => Ok(Pictures(vec![s])),
            Value::Null => Ok(Pictures(Vec::new())),
            Value::Array(a) => a
                .into_iter()
                .map(|v| match v {
                    Value::String(s) => Ok(s),
                    Value::Null => Ok(String::new()),
                    _ => Err(D::Error::custom(WRONG)),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Pictures),
            _ => Err(D::Error::custom(WRONG)),
        }
    }
}

impl Serialize for Pictures {
    /// Writes one picture as its name, so files with one picture a role read as they always have.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.len() == 1 { self.0[0].serialize(s) } else { self.0.serialize(s) }
    }
}

/// Names the pictures in the archive for each role (`ARTWORK_ROLES`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Artwork(pub BTreeMap<String, Pictures>);

impl Deref for Artwork {
    type Target = BTreeMap<String, Pictures>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Artwork {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Artwork {
    /// The picture shown for a role, empty when it has none.
    pub fn first(&self, role: &str) -> &str {
        self.0.get(role).and_then(|p| p.first()).map_or("", String::as_str)
    }
}

fn valid_role(role: &str) -> Result<(), Error> {
    if !ARTWORK_ROLES.contains(&role) {
        return Err(msg(format!("{role:?} is not an artwork role: use {}", ARTWORK_ROLES.join(", "))));
    }
    Ok(())
}

fn picture_for(b: &[u8]) -> Result<&'static str, Error> {
    let ext = archive::image_type(b);
    if ext.is_empty() {
        return Err(msg("pictures have to be JPEG, PNG or WebP"));
    }
    Ok(ext)
}

impl Doc {
    /// Puts a picture in the archive as the one shown for a role, in place of the one shown
    /// before; the role's other pictures stay. Gives the name it was stored under.
    pub fn set_image(&mut self, role: &str, b: &[u8]) -> Result<String, Error> {
        valid_role(role)?;
        let ext = picture_for(b)?;
        self.ensure_game();
        let name = self.free_image_name(role, ext, true);
        archive::check_image(&name, b)?;
        let old: Vec<String> = self.game.as_ref().and_then(|g| g.artwork.0.get(role)).map(|p| p.0.clone()).unwrap_or_default();
        let mut shown = vec![name.clone()];
        if !old.is_empty() {
            if old[0] != name {
                self.files.remove(&old[0]);
            }
            shown.extend_from_slice(&old[1..]);
        }
        let new = Pictures(shown);
        self.files.insert(name.clone(), b.to_vec());
        self.game.as_mut().expect("ensured").artwork.0.insert(role.to_string(), new);
        Ok(name)
    }

    /// Adds a picture for a role after the ones it has.
    pub fn add_image(&mut self, role: &str, b: &[u8]) -> Result<String, Error> {
        valid_role(role)?;
        let ext = picture_for(b)?;
        self.ensure_game();
        if self.game.as_ref().expect("ensured").artwork.0.get(role).map_or(0, |p| p.len()) >= MAX_PICTURES_PER_ROLE {
            return Err(msg(format!("{role} already has {MAX_PICTURES_PER_ROLE} pictures, the most a file holds")));
        }
        let name = self.free_image_name(role, ext, false);
        archive::check_image(&name, b)?;
        self.files.insert(name.clone(), b.to_vec());
        self.game.as_mut().expect("ensured").artwork.0.entry(role.to_string()).or_default().push(name.clone());
        Ok(name)
    }

    /// Takes one picture out of a role, or every one when `name` is empty. Says whether any went.
    pub fn remove_image(&mut self, role: &str, name: &str) -> bool {
        let Some(g) = self.game.as_mut() else { return false };
        let p = g.artwork.0.get(role).cloned().unwrap_or_default();
        let mut keep = Vec::new();
        let mut gone = false;
        for n in p.0 {
            if name.is_empty() || n == name {
                self.files.remove(&n);
                gone = true;
                continue;
            }
            keep.push(n);
        }
        if keep.is_empty() {
            g.artwork.0.remove(role);
        } else {
            g.artwork.0.insert(role.to_string(), Pictures(keep));
        }
        gone
    }

    /// Makes one of a role's pictures the one shown.
    pub fn show_first(&mut self, role: &str, name: &str) -> bool {
        let Some(g) = self.game.as_mut() else { return false };
        let Some(p) = g.artwork.0.get(role) else { return false };
        let Some(i) = p.iter().position(|n| n == name) else { return false };
        let mut out = vec![name.to_string()];
        out.extend_from_slice(&p[..i]);
        out.extend_from_slice(&p[i + 1..]);
        g.artwork.0.insert(role.to_string(), Pictures(out));
        true
    }

    /// `images/<role><ext>` for the first picture, else `images/<role>-<n><ext>` with the lowest
    /// n not in use.
    fn free_image_name(&self, role: &str, ext: &str, first: bool) -> String {
        let in_use = |n: &str| {
            self.files.contains_key(n) || self.game.as_ref().is_some_and(|g| g.artwork.values().any(|p| p.iter().any(|q| q == n)))
        };
        let base = format!("images/{role}{ext}");
        let shown = self.game.as_ref().map_or("", |g| g.artwork.first(role));
        if first && (shown == base || !in_use(&base)) {
            return base;
        }
        (2..).map(|n| format!("images/{role}-{n}{ext}")).find(|c| !in_use(c)).expect("unbounded")
    }
}
