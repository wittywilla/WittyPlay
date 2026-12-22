//! A game's .wittyplay as the standard files beside it.

use crate::config::{config_lines, merge_config, remap_lines};
use crate::nfo::nfo_of;
use crate::pictures::picture_name;
use std::collections::BTreeSet;
use wittyplay_file::{Details, Doc};

/// Which files [`write_out`] makes.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Leaves these out: "nfo", "pictures", "remap", "config".
    pub skip: BTreeSet<String>,
}

/// One file to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Its name.
    pub name: String,
    /// What's in it.
    pub data: Vec<u8>,
    /// For the first picture of a role, the role: a gamelist.xml may point at it.
    pub role: String,
    /// It holds what was there before too, so it takes that file's place without asking.
    pub merged: bool,
}

/// The files that say what a game's .wittyplay says, named after `base`. The game's console is what
/// its own file says, else `console`. `old` gives what is in a .rmp or .cfg now, whose other lines
/// are kept. The folder's gamelist.xml is made by [`update_gamelist`](crate::update_gamelist).
pub fn write_out(base: &str, d: &Doc, console: &str, opt: &Options, old: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Vec<Part>, String> {
    if d.game.is_none() && d.controls.is_none() {
        return Err("this .wittyplay says nothing to write out".into());
    }
    let mut out = Vec::new();
    let part = |name: String, data: Vec<u8>, role: &str| Part { name, data, role: role.into(), merged: false };
    if let Some(g) = &d.game {
        if !opt.skip.contains("pictures") {
            let shots = std::iter::once(("screenshot", g.screenshots.as_slice()));
            for (role, names) in g.artwork.iter().map(|(r, n)| (r.as_str(), n.as_slice())).chain(shots) {
                for (i, name) in names.iter().enumerate() {
                    let ext = name.rfind('.').map_or(String::new(), |i| name[i..].to_lowercase());
                    if let Some(b) = d.files.get(name)
                        && let Some(to) = picture_name(base, role, i, &ext)
                    {
                        out.push(part(to, b.clone(), if i == 0 { role } else { "" }));
                    }
                }
            }
        }
        if !opt.skip.contains("nfo") {
            let mut nd = d.clone();
            if let Some(m) = &g.details
                && m.console.is_empty()
                && !console.is_empty()
            {
                let c = Details { console: console.to_string(), ..m.clone() };
                nd = Doc::default();
                nd.game = Some(wittyplay_file::About { details: Some(c), ..Default::default() });
            }
            if let Some(b) = nfo_of(&nd) {
                out.push(part(format!("{base}.nfo"), b, ""));
            }
        }
    }
    if let Some(c) = &d.controls {
        let set = c.for_console(console);
        for (skip, ext, lines) in [("remap", ".rmp", remap_lines(&set)), ("config", ".cfg", config_lines(&set))] {
            if opt.skip.contains(skip) || lines.is_empty() {
                continue;
            }
            let name = format!("{base}{ext}");
            if let Some(b) = merge_config(&old(&name).unwrap_or_default(), &lines) {
                out.push(Part { merged: true, ..part(name, b, "") });
            }
        }
    }
    Ok(out)
}
