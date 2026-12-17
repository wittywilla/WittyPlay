//! Pictures beside a game: media/<kind>/<game>.<ext>, as scrapers lay them out, and
//! <game>-<kind>.<ext> beside the game itself.

use crate::{is_digits, is_file};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use wittyplay_file::{MAX_PICTURES_PER_ROLE, MAX_SCREENSHOTS};

pub(crate) struct PictureKind {
    /// A .wittyplay artwork role, or "screenshot".
    pub role: &'static str,
    /// The media folder written to.
    pub folder: &'static str,
    pub read: &'static [&'static str],
}

pub(crate) const PICTURE_KINDS: &[PictureKind] = &[
    PictureKind { role: "boxfront", folder: "box2dfront", read: &["box2dfront", "boxfront", "covers", "boxart", "box2d"] },
    PictureKind { role: "boxback", folder: "box2dback", read: &["box2dback", "boxback"] },
    PictureKind { role: "boxspine", folder: "box2dside", read: &["box2dside", "boxside", "boxspine"] },
    PictureKind { role: "media", folder: "physicalmedia", read: &["physicalmedia", "support", "cartridge", "disc"] },
    PictureKind { role: "logo", folder: "wheel", read: &["wheel", "logo", "logos"] },
    PictureKind { role: "marquee", folder: "marquee", read: &["marquee", "marquees"] },
    PictureKind { role: "banner", folder: "banner", read: &["banner", "banners"] },
    PictureKind { role: "titlescreen", folder: "titlescreen", read: &["titlescreen", "titleshot", "titles"] },
    PictureKind { role: "fanart", folder: "fanart", read: &["fanart", "background", "backgrounds"] },
    PictureKind { role: "snapshot", folder: "videosnap", read: &["videosnap", "snapshot"] },
    PictureKind { role: "icon", folder: "icon", read: &["icon", "icons"] },
    PictureKind { role: "screenshot", folder: "screenshot", read: &["screenshot", "screenshots", "snap", "snaps"] },
];

/// Suffixes beside the game: Game-thumb.png and the like, in the order they are looked for.
const SUFFIXES: &[(&str, &str)] = &[
    ("-back", "boxback"),
    ("-banner", "banner"),
    ("-box", "boxfront"),
    ("-boxart", "boxfront"),
    ("-boxback", "boxback"),
    ("-boxfront", "boxfront"),
    ("-cart", "media"),
    ("-cover", "boxfront"),
    ("-disc", "media"),
    ("-fanart", "fanart"),
    ("-icon", "icon"),
    ("-image", "screenshot"),
    ("-logo", "logo"),
    ("-marquee", "marquee"),
    ("-screenshot", "screenshot"),
    ("-thumb", "boxfront"),
    ("-titlescreen", "titlescreen"),
    ("-wheel", "logo"),
];

pub(crate) const PICTURE_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".webp"];

fn max_per_role(role: &str) -> usize {
    if role == "screenshot" { MAX_SCREENSHOTS } else { MAX_PICTURES_PER_ROLE }
}

/// Finds a game's pictures by role, the one to show first first. A role may have several: Game.png,
/// then Game-2.png or Game-02.png... in a media folder, and Game-boxart.png, then
/// Game-boxart-2.png... beside the game. Numbered extras are looked for only once the first is
/// found, so a folder of many games isn't listed for each of them.
pub(crate) fn pictures_beside(dir: &Path, base: &str) -> BTreeMap<String, Vec<PathBuf>> {
    let mut out: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut add = |role: &str, p: PathBuf| {
        let list = out.entry(role.to_string()).or_default();
        if !list.contains(&p) && list.len() < max_per_role(role) {
            list.push(p);
        }
    };
    for k in PICTURE_KINDS {
        for folder in k.read {
            for root in [dir.join("media").join(folder), dir.join(folder)] {
                let mut found = false;
                for ext in PICTURE_EXTS {
                    let p = root.join(format!("{base}{ext}"));
                    if is_file(&p, 0) {
                        add(k.role, p);
                        found = true;
                    }
                }
                if found || k.role == "screenshot" {
                    for p in numbered(&root, base) {
                        add(k.role, p);
                    }
                }
            }
        }
    }
    for (suffix, role) in SUFFIXES {
        for root in [dir.to_path_buf(), dir.join("images")] {
            for ext in PICTURE_EXTS {
                let p = root.join(format!("{base}{suffix}{ext}"));
                if is_file(&p, 0) {
                    add(role, p);
                    for n in 2..=max_per_role(role) {
                        let q = root.join(format!("{base}{suffix}-{n}{ext}"));
                        if !is_file(&q, 0) {
                            break;
                        }
                        add(role, q);
                    }
                }
            }
        }
    }
    out.retain(|_, v| !v.is_empty());
    out
}

fn ext_of(name: &str) -> &str {
    name.rfind('.').map_or("", |i| &name[i..])
}

/// Finds Game-2.png, Game-02.png... in a folder, at most 32.
fn numbered(root: &Path, base: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(root) else { return Vec::new() };
    let mut names: Vec<(String, bool)> =
        rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_file()))).collect();
    names.sort();
    let prefix = format!("{}-", base.to_lowercase());
    let mut out = Vec::new();
    for (name, regular) in names {
        if !regular || !name.to_lowercase().starts_with(&prefix) {
            continue;
        }
        let ext = ext_of(&name);
        let Some(stem) = name.get(base.len() + 1..name.len() - ext.len().min(name.len())) else { continue };
        if is_digits(stem) && stem.len() <= 3 && PICTURE_EXTS.contains(&ext.to_lowercase().as_str()) {
            out.push(root.join(&name));
        }
        if out.len() == MAX_PICTURES_PER_ROLE {
            break;
        }
    }
    out.sort_by_key(|p| number_of(p));
    out
}

/// The number at the end of Game-12.png.
fn number_of(p: &Path) -> u64 {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = &name[..name.len() - ext_of(&name).len()];
    let tail = stem.rfind('-').map_or(stem, |i| &stem[i + 1..]);
    tail.bytes().fold(0u64, |n, c| n * 10 + u64::from(c.wrapping_sub(b'0')))
}

/// The media folder a role is written to.
pub(crate) fn picture_folder(role: &str) -> &'static str {
    PICTURE_KINDS.iter().find(|k| k.role == role).map_or("", |k| k.folder)
}
