//! Writing a game's .wittyplay out to the standard files beside it.

use crate::config::{config_lines, merge_config_file, remap_lines};
use crate::gamelist::write_gamelist_entry;
use crate::nfo::nfo_of;
use crate::pictures::picture_folder;
use crate::{base_of, write_atomic};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use wittyplay_file::{Details, Doc};

/// How far `write_out` may go.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Replaces an .nfo or a picture that is already there. Without it they are kept.
    pub overwrite: bool,
    /// Leaves these out: "gamelist", "nfo", "pictures", "remap", "config".
    pub skip: BTreeSet<String>,
}

/// What `write_out` wrote, as paths relative to the game's folder.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Written {
    /// Files written.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// There already, and not to be replaced.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
    /// What went wrong, per file.
    #[serde(rename = "problems", skip_serializing_if = "Vec::is_empty")]
    pub problem: Vec<String>,
}

struct Ctx<'a> {
    dir: &'a Path,
    overwrite: bool,
    w: Written,
}

impl Ctx<'_> {
    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(self.dir).map_or_else(|_| p.to_string_lossy().into_owned(), |r| r.to_string_lossy().replace('\\', "/"))
    }

    fn write(&mut self, p: &Path, b: &[u8]) {
        if !self.overwrite && std::fs::symlink_metadata(p).is_ok() {
            let r = self.rel(p);
            self.w.kept.push(r);
            return;
        }
        let r = self.rel(p);
        if let Some(parent) = p.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            self.w.problem.push(format!("{r}: {e}"));
            return;
        }
        match write_atomic(p, b) {
            Ok(()) => self.w.files.push(r),
            Err(e) => self.w.problem.push(format!("{r}: {e}")),
        }
    }
}

/// Writes a game's .wittyplay out to the standard files beside it. The game's console is what its
/// own file says, else `console`.
pub fn write_out(game_path: &Path, d: Option<&Doc>, console: &str, opt: &Options) -> Result<Written, String> {
    let Some(d) = d.filter(|d| d.game.is_some() || d.controls.is_some()) else {
        return Err("this .wittyplay says nothing to write out".into());
    };
    let dir = game_path.parent().unwrap_or(Path::new("")).to_path_buf();
    let base = base_of(game_path);
    let file = game_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut cx = Ctx { dir: &dir, overwrite: opt.overwrite, w: Written::default() };
    let mut pics: BTreeMap<String, PathBuf> = BTreeMap::new();
    let ext_of = |name: &str| name.rfind('.').map_or(String::new(), |i| name[i..].to_lowercase());
    if let Some(g) = &d.game {
        if !opt.skip.contains("pictures") {
            for (role, names) in g.artwork.iter() {
                let folder = picture_folder(role);
                if folder.is_empty() {
                    continue;
                }
                for (i, name) in names.iter().enumerate() {
                    let Some(b) = d.files.get(name) else { continue };
                    let ext = ext_of(name);
                    if i == 0 {
                        let p = dir.join("media").join(folder).join(format!("{base}{ext}"));
                        cx.write(&p, b);
                        pics.insert(role.clone(), p);
                        continue;
                    }
                    // The others as Game-02.png, Game-03.png...: never over a file already there.
                    let p = dir.join("media").join(folder).join(format!("{base}-{:02}{ext}", i + 1));
                    if std::fs::symlink_metadata(&p).is_ok() {
                        let r = cx.rel(&p);
                        cx.w.kept.push(r);
                        continue;
                    }
                    cx.write(&p, b);
                }
            }
            for (i, name) in g.screenshots.iter().enumerate() {
                let Some(b) = d.files.get(name) else { continue };
                let mut p = dir.join("media").join("screenshot").join(format!("{base}{}", ext_of(name)));
                if i > 0 {
                    p = dir.join("media").join("screenshot").join(format!("{base}-{:02}{}", i + 1, ext_of(name)));
                } else {
                    pics.insert("screenshot".into(), p.clone());
                }
                cx.write(&p, b);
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
                cx.write(&dir.join(format!("{base}.nfo")), &b);
            }
        }
        if !opt.skip.contains("gamelist") {
            match write_gamelist_entry(&dir, &file, d, &pics) {
                Err(e) => cx.w.problem.push(format!("gamelist.xml: {e}")),
                Ok(()) => cx.w.files.push("gamelist.xml".into()),
            }
        }
    }
    if let Some(c) = &d.controls {
        let set = c.for_console(console);
        for (skip, ext, lines) in [("remap", ".rmp", remap_lines(&set)), ("config", ".cfg", config_lines(&set))] {
            if opt.skip.contains(skip) || lines.is_empty() {
                continue;
            }
            let p = dir.join(format!("{base}{ext}"));
            let r = cx.rel(&p);
            match merge_config_file(&p, &lines) {
                Err(e) => cx.w.problem.push(format!("{r}: {e}")),
                Ok(true) => cx.w.files.push(r),
                Ok(false) => cx.w.kept.push(r),
            }
        }
    }
    if cx.w.files.is_empty()
        && let Some(p) = cx.w.problem.first()
    {
        return Err(p.clone());
    }
    Ok(cx.w)
}
