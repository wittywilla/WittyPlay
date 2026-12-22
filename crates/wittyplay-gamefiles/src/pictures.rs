//! Pictures beside a game, named <game>-<kind>.<ext> as media managers name them, or after the
//! game alone for its box.

use crate::Names;
use wittyplay_file::{MAX_PICTURES_PER_ROLE, MAX_SCREENSHOTS};

/// What follows the game's name, and the role it means, in the order they are looked for.
const SUFFIXES: &[(&str, &str)] = &[
    ("", "boxfront"),
    ("-boxart", "boxfront"),
    ("-boxfront", "boxfront"),
    ("-box", "boxfront"),
    ("-cover", "boxfront"),
    ("-poster", "boxfront"),
    ("-thumb", "boxfront"),
    ("-boxback", "boxback"),
    ("-back", "boxback"),
    ("-boxspine", "boxspine"),
    ("-media", "media"),
    ("-cart", "media"),
    ("-disc", "media"),
    ("-logo", "logo"),
    ("-clearlogo", "logo"),
    ("-wheel", "logo"),
    ("-marquee", "marquee"),
    ("-banner", "banner"),
    ("-titlescreen", "titlescreen"),
    ("-fanart", "fanart"),
    ("-backdrop", "fanart"),
    ("-background", "fanart"),
    ("-snapshot", "snapshot"),
    ("-icon", "icon"),
    ("-screenshot", "screenshot"),
    ("-image", "screenshot"),
];

/// What the pictures of each role are written as.
const WRITTEN: &[(&str, &str)] = &[
    ("boxfront", "-boxart"),
    ("boxback", "-boxback"),
    ("boxspine", "-boxspine"),
    ("media", "-media"),
    ("logo", "-logo"),
    ("marquee", "-marquee"),
    ("banner", "-banner"),
    ("titlescreen", "-titlescreen"),
    ("fanart", "-fanart"),
    ("snapshot", "-snapshot"),
    ("icon", "-icon"),
    ("screenshot", "-screenshot"),
];

const EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".webp"];

fn max_per_role(role: &str) -> usize {
    if role == "screenshot" { MAX_SCREENSHOTS } else { MAX_PICTURES_PER_ROLE }
}

/// Finds a game's pictures by role, the one to show first first. A role may have several:
/// Game-boxart.png, then Game-boxart-2.png or Game-boxart-02.png, with no gap.
pub(crate) fn pictures_beside(folder: &Names, base: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (suffix, role) in SUFFIXES {
        for ext in EXTS {
            let Some(first) = folder.get(&format!("{base}{suffix}{ext}")) else { continue };
            let mut names = vec![first];
            // "Game-2.png" may be the box of a game called "Game-2".
            for n in 2..=if suffix.is_empty() { 1 } else { max_per_role(role) } {
                let more = [format!("{base}{suffix}-{n}{ext}"), format!("{base}{suffix}-{n:02}{ext}")];
                let Some(name) = more.iter().find_map(|m| folder.get(m)) else { break };
                names.push(name);
            }
            for name in names {
                if out.iter().filter(|(r, _)| r == role).count() < max_per_role(role) {
                    out.push((role.to_string(), name.to_string()));
                }
            }
        }
    }
    out
}

/// The name the `i`th picture of a role is written under, from 0.
pub(crate) fn picture_name(base: &str, role: &str, i: usize, ext: &str) -> Option<String> {
    let (_, suffix) = WRITTEN.iter().find(|(r, _)| *r == role)?;
    Some(if i == 0 { format!("{base}{suffix}{ext}") } else { format!("{base}{suffix}-{}{ext}", i + 1) })
}
