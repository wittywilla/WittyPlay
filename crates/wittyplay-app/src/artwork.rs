// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The pictures of pages: read at the size they are shown, and let go of when there are too many.

use image::{ImageReader, Limits, imageops::FilterType};
use std::{collections::HashMap, io::Cursor, sync::Arc};
use witty_paint::{Pictures, Pixmap};

/// The most memory pictures take, in bytes.
const MOST: usize = 96 << 20;
const LARGEST_SIDE: u32 = 16384;

struct One {
    seen: u64,
    asked: (u32, u32),
    bytes: usize,
    coming: bool,
    /// Its file has no more pixels to give.
    whole: bool,
}

/// The pictures there are.
#[derive(Default)]
pub struct Artwork {
    /// What the window draws from.
    pub pictures: Pictures,
    all: HashMap<String, One>,
    clock: u64,
}

/// A read picture, and whether it is as large as its file.
pub type Read = (Arc<Pixmap>, bool);

impl Artwork {
    /// A picture is on the screen at this size. `true`: it has to be read.
    pub fn wants(&mut self, url: &str, size: (u32, u32)) -> bool {
        self.clock += 1;
        let clock = self.clock;
        match self.all.get_mut(url) {
            None => {
                self.all.insert(url.to_owned(), One { seen: clock, asked: size, bytes: 0, coming: true, whole: false });
                true
            }
            Some(one) => {
                one.seen = clock;
                // A little too small is good enough. One that couldn't be read isn't asked for again.
                let small = size.0 * 5 > one.asked.0 * 6 || size.1 * 5 > one.asked.1 * 6;
                let again = !one.coming && one.bytes > 0 && !one.whole && small;
                if again {
                    (one.coming, one.asked) = (true, size);
                }
                again
            }
        }
    }

    /// A picture was read, or can't be.
    pub fn came(&mut self, url: &str, read: Option<Read>) {
        let Some(one) = self.all.get_mut(url) else { return };
        one.coming = false;
        let Some((picture, whole)) = read else { return };
        one.bytes = usize::from(picture.width()) * usize::from(picture.height()) * 4;
        one.whole = whole;
        self.pictures.insert(url, picture);
        let mut sum: usize = self.all.values().map(|o| o.bytes).sum();
        while sum > MOST {
            // What was on the screen just now stays, however much it is.
            let old = self.all.iter().filter(|(_, o)| o.bytes > 0 && o.seen + 64 < self.clock).min_by_key(|(_, o)| o.seen);
            let Some(url) = old.map(|(url, _)| url.clone()) else { break };
            sum -= self.all.remove(&url).map_or(0, |o| o.bytes);
        }
        let all = &self.all;
        self.pictures.retain(|url| all.contains_key(url));
    }

    /// Forgets the pictures whose address starts with this: they are others now.
    pub fn forget(&mut self, start: &str) {
        self.all.retain(|url, _| !url.starts_with(start));
        let all = &self.all;
        self.pictures.retain(|url| all.contains_key(url));
    }
}

/// Reads a picture no larger than its place needs.
pub fn read(bytes: &[u8], size: (u32, u32)) -> Option<Read> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(LARGEST_SIDE), Some(LARGEST_SIDE));
    reader.limits(limits);
    let picture = reader.decode().map_err(|e| log::warn!("A picture can't be read: {e}")).ok()?;
    let (w, h) = (picture.width().max(1) as f32, picture.height().max(1) as f32);
    let scale = (size.0 as f32 / w).max(size.1 as f32 / h);
    let whole = scale >= 1.0;
    let side = |long: f32| (long * scale).ceil().max(1.0) as u32;
    let picture = if whole { picture } else { picture.resize_exact(side(w), side(h), FilterType::CatmullRom) }.into_rgba8();
    Some((Pictures::from_rgba(picture.width(), picture.height(), &picture)?, whole))
}
